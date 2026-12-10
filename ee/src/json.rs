//! Tiny JSON writer with Python-compatible float formatting (repr of a float, `round(x, 4)`).

pub struct Js {
    pub s: String,
}

/// Small stack buffer for `{:e}` output (no allocation per float).
struct Buf {
    b: [u8; 64],
    n: usize,
}

impl std::fmt::Write for Buf {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let e = self.n + s.len();
        if e > self.b.len() {
            return Err(std::fmt::Error);
        }
        self.b[self.n..e].copy_from_slice(s.as_bytes());
        self.n = e;
        Ok(())
    }
}

/// Python `repr(float)`: shortest round-trip digits, exponent form when exp < -4 or exp >= 16.
/// `sci` is Rust's `{:e}` output, e.g. "-1.25e-3", "3e2".
fn py_repr_digits(sci: &[u8], out: &mut String) {
    let epos = sci.iter().position(|&c| c == b'e').unwrap();
    let (mant, exps) = (&sci[..epos], &sci[epos + 1..]);
    let exp: i32 = std::str::from_utf8(exps).unwrap().parse().unwrap();
    let (neg, mant) = if mant[0] == b'-' { (true, &mant[1..]) } else { (false, mant) };
    let mut digits = [0u8; 40];
    let mut nd = 0;
    for &c in mant {
        if c != b'.' {
            digits[nd] = c;
            nd += 1;
        }
    }
    let d = std::str::from_utf8(&digits[..nd]).unwrap();
    if neg {
        out.push('-');
    }
    if !(-4..16).contains(&exp) {
        out.push_str(&d[..1]);
        if nd > 1 {
            out.push('.');
            out.push_str(&d[1..]);
        }
        out.push('e');
        out.push(if exp < 0 { '-' } else { '+' });
        let e = exp.unsigned_abs();
        if e < 10 {
            out.push('0');
        }
        out.push_str(&e.to_string());
        return;
    }
    let decpt = exp + 1;
    if decpt <= 0 {
        out.push_str("0.");
        for _ in 0..(-decpt) {
            out.push('0');
        }
        out.push_str(d);
    } else if decpt as usize >= nd {
        out.push_str(d);
        for _ in 0..(decpt as usize - nd) {
            out.push('0');
        }
        out.push_str(".0");
    } else {
        out.push_str(&d[..decpt as usize]);
        out.push('.');
        out.push_str(&d[decpt as usize..]);
    }
}

const SIXTEENTHS: [&str; 16] = [
    ".0", ".0625", ".125", ".1875", ".25", ".3125", ".375", ".4375", ".5", ".5625", ".625", ".6875", ".75", ".8125", ".875",
    ".9375",
];

pub fn fmt_f64(x: f64, out: &mut String) {
    use std::fmt::Write;
    if !x.is_finite() {
        out.push_str("null");
    } else if x == 0.0 {
        out.push_str(if x.is_sign_negative() { "-0.0" } else { "0.0" });
    } else {
        let s = x * 16.0;
        if s.abs() < 1e15 && s == s.trunc() {
            // exact multiple of 1/16 (GS coordinates): repr is integer part + one of 16 fractions
            let k = s.abs() as u64;
            if x < 0.0 {
                out.push('-');
            }
            let _ = write!(out, "{}", k >> 4);
            out.push_str(SIXTEENTHS[(k & 15) as usize]);
            return;
        }
        let mut b = Buf { b: [0; 64], n: 0 };
        let _ = write!(b, "{:e}", x);
        py_repr_digits(&b.b[..b.n], out);
    }
}

pub fn fmt_f32(x: f32, out: &mut String) {
    use std::fmt::Write;
    if !x.is_finite() {
        out.push_str("null");
    } else if x == 0.0 {
        out.push_str(if x.is_sign_negative() { "-0.0" } else { "0.0" });
    } else {
        let mut b = Buf { b: [0; 64], n: 0 };
        let _ = write!(b, "{:e}", x);
        py_repr_digits(&b.b[..b.n], out);
    }
}

/// Python round(x, 4) (correctly rounded, ties to even, like Rust's fixed-precision formatting).
pub fn round4(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let s = x * 16.0;
    if s.abs() < 1e15 && s == s.trunc() {
        return x; // multiples of 1/16 have at most 4 decimals
    }
    use std::fmt::Write;
    let mut b = Buf { b: [0; 64], n: 0 };
    if write!(b, "{:.4}", x).is_err() {
        return format!("{:.4}", x).parse().unwrap();
    }
    std::str::from_utf8(&b.b[..b.n]).unwrap().parse().unwrap()
}

impl Js {
    pub fn new() -> Js {
        Js { s: String::with_capacity(1 << 16) }
    }
    pub fn raw(&mut self, t: &str) {
        self.s.push_str(t);
    }
    pub fn key(&mut self, k: &str) {
        let c = self.s.as_bytes().last().copied();
        if c != Some(b'{') && c != Some(b'[') {
            self.s.push(',');
        }
        self.s.push('"');
        self.s.push_str(k);
        self.s.push_str("\":");
    }
    pub fn sep(&mut self) {
        let c = self.s.as_bytes().last().copied();
        if c != Some(b'{') && c != Some(b'[') {
            self.s.push(',');
        }
    }
    pub fn int(&mut self, v: i64) {
        self.s.push_str(&v.to_string());
    }
    pub fn f64(&mut self, v: f64) {
        fmt_f64(v, &mut self.s);
    }
    pub fn f32(&mut self, v: f32) {
        fmt_f32(v, &mut self.s);
    }
    pub fn str(&mut self, v: &str) {
        self.s.push('"');
        for ch in v.chars() {
            match ch {
                '"' => self.s.push_str("\\\""),
                '\\' => self.s.push_str("\\\\"),
                c if (c as u32) < 0x20 || (c as u32) > 0x7e => self.s.push_str(&format!("\\u{:04x}", c as u32)),
                c => self.s.push(c),
            }
        }
        self.s.push('"');
    }
    pub fn null(&mut self) {
        self.s.push_str("null");
    }
}

impl Default for Js {
    fn default() -> Self {
        Js::new()
    }
}
