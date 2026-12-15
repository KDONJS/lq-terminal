//! Aritmética entera de `set /a` (como cmd): + - * / % ( ), unarios - + ! ~,
//! & | ^ << >>, variables por nombre y asignaciones = += -= *= /= %=.

use std::env;

pub fn assign(s: &str) -> Result<i64, String> {
    if let Some(i) = s.find('=') {
        let lhs = s[..i].trim();
        let (name, op) = match lhs.chars().last() {
            Some(c) if "+-*/%".contains(c) => (lhs[..lhs.len() - 1].trim(), Some(c)),
            _ => (lhs, None),
        };
        if is_ident(name) {
            let rhs = eval(&s[i + 1..])?;
            let cur = var(name);
            let v = match op {
                None => rhs,
                Some('+') => cur.wrapping_add(rhs),
                Some('-') => cur.wrapping_sub(rhs),
                Some('*') => cur.wrapping_mul(rhs),
                Some('/') => cur.checked_div(rhs).ok_or("división por cero")?,
                _ => cur.checked_rem(rhs).ok_or("división por cero")?,
            };
            env::set_var(name, v.to_string());
            return Ok(v);
        }
    }
    eval(s)
}

pub fn eval(s: &str) -> Result<i64, String> {
    let mut p = P { c: s.chars().collect(), i: 0 };
    let v = p.bitor()?;
    p.ws();
    if p.i < p.c.len() {
        return Err(format!("expresión no válida cerca de «{}»", p.c[p.i..].iter().collect::<String>()));
    }
    Ok(v)
}

fn is_ident(s: &str) -> bool {
    let mut c = s.chars();
    c.next().is_some_and(|x| x.is_alphabetic() || x == '_') && c.all(|x| x.is_alphanumeric() || x == '_')
}

fn var(name: &str) -> i64 {
    env::var(name).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0)
}

struct P {
    c: Vec<char>,
    i: usize,
}

impl P {
    fn ws(&mut self) {
        while self.c.get(self.i).is_some_and(|c| c.is_whitespace()) {
            self.i += 1;
        }
    }

    fn eat(&mut self, s: &str) -> bool {
        self.ws();
        let n = s.chars().count();
        if self.c.len() >= self.i + n && self.c[self.i..self.i + n].iter().copied().eq(s.chars()) {
            self.i += n;
            true
        } else {
            false
        }
    }

    fn bitor(&mut self) -> Result<i64, String> {
        let mut v = self.bitxor()?;
        while self.eat("|") {
            v |= self.bitxor()?;
        }
        Ok(v)
    }

    fn bitxor(&mut self) -> Result<i64, String> {
        let mut v = self.bitand()?;
        while self.eat("^") {
            v ^= self.bitand()?;
        }
        Ok(v)
    }

    fn bitand(&mut self) -> Result<i64, String> {
        let mut v = self.shift()?;
        while self.eat("&") {
            v &= self.shift()?;
        }
        Ok(v)
    }

    fn shift(&mut self) -> Result<i64, String> {
        let mut v = self.sum()?;
        loop {
            if self.eat("<<") {
                v = v.wrapping_shl(self.sum()? as u32);
            } else if self.eat(">>") {
                v = v.wrapping_shr(self.sum()? as u32);
            } else {
                return Ok(v);
            }
        }
    }

    fn sum(&mut self) -> Result<i64, String> {
        let mut v = self.product()?;
        loop {
            if self.eat("+") {
                v = v.wrapping_add(self.product()?);
            } else if self.eat("-") {
                v = v.wrapping_sub(self.product()?);
            } else {
                return Ok(v);
            }
        }
    }

    fn product(&mut self) -> Result<i64, String> {
        let mut v = self.unary()?;
        loop {
            if self.eat("*") {
                v = v.wrapping_mul(self.unary()?);
            } else if self.eat("/") {
                v = v.checked_div(self.unary()?).ok_or("división por cero")?;
            } else if self.eat("%") {
                v = v.checked_rem(self.unary()?).ok_or("división por cero")?;
            } else {
                return Ok(v);
            }
        }
    }

    fn unary(&mut self) -> Result<i64, String> {
        if self.eat("-") {
            return Ok(self.unary()?.wrapping_neg());
        }
        if self.eat("+") {
            return self.unary();
        }
        if self.eat("!") {
            return Ok((self.unary()? == 0) as i64);
        }
        if self.eat("~") {
            return Ok(!self.unary()?);
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<i64, String> {
        if self.eat("(") {
            let v = self.bitor()?;
            if !self.eat(")") {
                return Err("falta ')'".into());
            }
            return Ok(v);
        }
        self.ws();
        let start = self.i;
        while self.c.get(self.i).is_some_and(|c| c.is_alphanumeric() || *c == '_') {
            self.i += 1;
        }
        let tok: String = self.c[start..self.i].iter().collect();
        if tok.is_empty() {
            return Err("falta un número".into());
        }
        if let Some(h) = tok.strip_prefix("0x").or_else(|| tok.strip_prefix("0X")) {
            return i64::from_str_radix(h, 16).map_err(|_| format!("número no válido: {tok}"));
        }
        if tok.starts_with(|c: char| c.is_ascii_digit()) {
            return tok.parse().map_err(|_| format!("número no válido: {tok}"));
        }
        Ok(var(&tok))
    }
}

#[cfg(test)]
mod tests {
    use super::eval;

    #[test]
    fn arithmetic() {
        assert_eq!(eval("2*(3+4)"), Ok(14));
        assert_eq!(eval("10 % 3 + -1"), Ok(0));
        assert_eq!(eval("1<<4 | 1"), Ok(17));
        assert_eq!(eval("0x10"), Ok(16));
        assert!(eval("1/0").is_err());
    }
}
