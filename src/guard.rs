//! Comprobaciones antes y después de ejecutar: órdenes que borrarían algo vital
//! (se piden confirmar) y "¿quisiste decir…?" cuando una orden no existe.

use crate::shell::Shell;

/// Si la orden borra o formatea una unidad entera, la carpeta de usuario o Windows,
/// devuelve el motivo para pedir confirmación.
pub fn danger(line: &str) -> Option<String> {
    for seg in line.split(['|', ';', '&']) {
        let mut words: Vec<String> = seg.split_whitespace().map(|w| w.trim_matches(['"', '\'']).to_string()).collect();
        // `sudo rm …` / `doas rm …`: se mira la orden de detrás (y se saltan sus opciones).
        // ponytail: opciones con valor (`sudo -u root rm`) no se saltan; basta para el caso común.
        if words.first().is_some_and(|w| w == "sudo" || w == "doas") {
            let skip = 1 + words[1..].iter().take_while(|w| w.starts_with('-')).count();
            words.drain(..skip.min(words.len()));
        }
        let Some(cmd) = words.first().map(|w| w.trim_start_matches('@').to_lowercase()) else { continue };
        let cmd = cmd.trim_end_matches(".exe").to_string();
        let args = &words[1..];
        let flags: Vec<String> = args.iter().filter(|a| a.starts_with('-') || a.starts_with('/') && a.len() <= 3).map(|a| a.to_lowercase()).collect();
        let targets = args.iter().filter(|a| !(a.starts_with('-') || (a.starts_with('/') && a.len() <= 3 && a.len() > 1)));
        let recursive = flags.iter().any(|f| {
            (f.starts_with('-') && !f.starts_with("--") && f.contains(['r', 'R'])) || f == "--recursive" || f == "/s" || f == "-recurse"
        });
        match cmd.as_str() {
            "rm" | "rmdir" | "rd" | "del" | "erase" | "remove-item" | "ri" if recursive || cmd == "del" || cmd == "erase" => {
                for t in targets {
                    // También con las variables ya sustituidas: `rm -rf $NOEXISTE/` es `rm -rf /`.
                    if let Some(what) = vital(t).or_else(|| vital(&expand_vars(t))) {
                        return Some(format!("esto borraría {what}"));
                    }
                }
            }
            "format" | "format.com" if args.iter().any(|a| is_drive(a)) => {
                return Some("esto formatearía una unidad".into());
            }
            "diskpart" | "cipher" if cmd == "diskpart" || flags.iter().any(|f| f.starts_with("/w")) => {
                return Some(format!("{cmd} puede borrar discos o espacio libre"));
            }
            _ => {}
        }
    }
    None
}

/// Sustituye `$NOMBRE`, `${NOMBRE}` y `%NOMBRE%` por su valor (vacío si no existe).
fn expand_vars(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let ident = |x: char| x.is_alphanumeric() || x == '_';
    while i < c.len() {
        let (name, next) = match c[i] {
            '$' if c.get(i + 1) == Some(&'{') => match c[i + 2..].iter().position(|&x| x == '}') {
                Some(j) => (c[i + 2..i + 2 + j].iter().collect::<String>(), i + 3 + j),
                None => (String::new(), i),
            },
            '$' => {
                let n: String = c[i + 1..].iter().take_while(|&&x| ident(x)).collect();
                let len = n.chars().count();
                (n, i + 1 + len)
            }
            '%' => match c[i + 1..].iter().position(|&x| x == '%') {
                Some(j) if j > 0 && c[i + 1..i + 1 + j].iter().all(|&x| ident(x)) => (c[i + 1..i + 1 + j].iter().collect(), i + 2 + j),
                _ => (String::new(), i),
            },
            _ => (String::new(), i),
        };
        if name.is_empty() {
            out.push(c[i]);
            i += 1;
        } else {
            out.push_str(&std::env::var(&name).unwrap_or_default());
            i = next;
        }
    }
    out
}

fn is_drive(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// ¿Es la raíz de una unidad, la carpeta de usuario o Windows (o todo lo que tienen dentro)?
fn vital(t: &str) -> Option<String> {
    let t = t.trim_end_matches(['*', '.']);
    let t = t.trim_end_matches(['\\', '/']);
    let lower = t.to_lowercase();
    if t.is_empty() {
        return Some("la raíz del disco".into());
    }
    if is_drive(t) {
        return Some(format!("toda la unidad {}", t.to_uppercase()));
    }
    if matches!(lower.as_str(), "~" | "$home" | "${home}" | "%userprofile%" | "$env:userprofile") {
        return Some("tu carpeta de usuario".into());
    }
    let home = crate::parse::home().to_lowercase();
    let home = home.trim_end_matches(['\\', '/']);
    if cfg!(windows) {
        let norm = lower.replace('/', "\\");
        if norm == home || norm == "c:\\users" {
            return Some("tu carpeta de usuario".into());
        }
        if norm == "c:\\windows" || norm == "%windir%" || norm == "%systemroot%" || norm == "c:\\program files" {
            return Some(format!("{t} (sistema)"));
        }
    } else {
        if lower == home || lower == "/users" || lower == "/home" {
            return Some("tu carpeta de usuario".into());
        }
        let sys = ["/system", "/library", "/applications", "/usr", "/etc", "/bin", "/sbin", "/var", "/private", "/opt", "/boot"];
        if sys.contains(&lower.as_str()) {
            return Some(format!("{t} (sistema)"));
        }
    }
    None
}

/// Corrige órdenes que no existen (`gti status` -> `git status`) comparando con los
/// internos, alias y programas del PATH. Devuelve la línea corregida.
pub fn did_you_mean(sh: &Shell, line: &str) -> Option<String> {
    let mut out = String::new();
    let mut changed = false;
    let mut rest = line;
    let mut at_cmd = true;
    let mut cmd = String::new();
    let mut arg_n = 0;
    while !rest.is_empty() {
        let ws = rest.len() - rest.trim_start().len();
        out.push_str(&rest[..ws]);
        rest = &rest[ws..];
        let end = rest.find(|c: char| c.is_whitespace() || "|&;".contains(c)).unwrap_or(rest.len());
        let (word, tail) = rest.split_at(end.max(rest.chars().next().map_or(0, |c| if "|&;".contains(c) { c.len_utf8() } else { 0 })));
        if word.chars().all(|c| "|&;".contains(c)) {
            out.push_str(word);
            at_cmd = true;
        } else if at_cmd {
            at_cmd = false;
            arg_n = 0;
            match (crate::editor::is_known(sh, word), crate::complete::closest(sh, word)) {
                (false, Some(fix)) => {
                    cmd = fix.clone();
                    out.push_str(&fix);
                    changed = true;
                }
                _ => {
                    cmd = word.to_string();
                    out.push_str(word);
                }
            }
        } else {
            // La suborden de git/cargo/npm: `git stauts` -> `git status`.
            arg_n += 1;
            let subs = crate::complete::subcommands(&cmd);
            let fix = (arg_n == 1 && !word.starts_with('-') && !subs.is_empty() && !subs.contains(&word))
                .then(|| subs.iter().map(|s| (distance(word, s), *s)).filter(|(d, _)| *d <= 2).min_by_key(|(d, _)| *d))
                .flatten();
            match fix {
                Some((_, s)) => {
                    out.push_str(s);
                    changed = true;
                }
                None => out.push_str(word),
            }
        }
        rest = tail;
    }
    changed.then_some(out)
}

/// Distancia de edición con transposiciones (Damerau-Levenshtein restringida).
pub fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.to_lowercase().chars().collect(), b.to_lowercase().chars().collect());
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, v) in d[0].iter_mut().enumerate() {
        *v = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dangerous() {
        assert!(danger("rm -rf /").is_some());
        assert!(danger("rm -rf ~").is_some());
        assert!(danger("rm -Rf C:\\").is_some());
        assert!(danger("rd /s /q c:").is_some());
        assert!(danger("del /s /q C:\\*").is_some());
        assert!(danger("echo hola && rm -rf $HOME").is_some());
        assert!(danger("format D:").is_some());
        assert!(danger("rm -rf target").is_none());
        assert!(danger("rm -rf ./node_modules").is_none());
        assert!(danger("rm archivo.txt").is_none());
        assert!(danger("ls /").is_none());
        // Variables vacías o que apuntan a algo vital
        assert!(danger("rm -rf $LUCQA_NO_EXISTE_XYZ/").is_some());
        assert!(danger("rm -rf ${LUCQA_NO_EXISTE_XYZ}/*").is_some());
        assert!(danger("rm -rf $LUCQA_NO_EXISTE_XYZ/build").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn dangerous_unix() {
        let home = crate::parse::home();
        assert!(danger(&format!("rm -rf {home}/")).is_some());
        assert!(danger("rm -rf /usr").is_some());
        assert!(danger("sudo rm -rf /etc/").is_some());
        assert!(danger("rm -rf /System").is_some());
        assert!(danger("rm -rf /usr/local/tmp-cosa").is_none());
    }

    #[test]
    fn typos() {
        assert_eq!(distance("gti", "git"), 1);
        assert_eq!(distance("claer", "clear"), 1);
        assert_eq!(distance("pyhton", "python"), 1);
        assert_eq!(distance("abc", "xyz"), 3);
        let sh = Shell::default();
        assert_eq!(did_you_mean(&sh, "claer"), Some("clear".into()));
        assert_eq!(did_you_mean(&sh, "echo hola | sotr -r"), Some("echo hola | sort -r".into()));
        assert_eq!(did_you_mean(&sh, "echo hola"), None);
        assert_eq!(did_you_mean(&sh, "git stauts"), Some("git status".into()));
        assert_eq!(did_you_mean(&sh, "git comit -m x"), Some("git commit -m x".into()));
        assert_eq!(did_you_mean(&sh, "git status"), None);
    }
}
