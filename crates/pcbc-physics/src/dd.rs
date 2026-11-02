//! Double-double arithmetic: a number held as the unevaluated sum of two f64 (`hi + lo`, |lo| <= ulp(hi)/2), about
//! 106 bits (32 decimal digits). It is what the Hoer-Love sum needs where its 64 terms cancel past double precision
//! (`inductance`): the Python tree evaluated the same sum in 45-digit `decimal`. The algorithms are the classical ones
//! (Dekker 1971; Knuth's two-sum; Hida, Li and Bailey, "Library for double-double and quad-double arithmetic", 2007):
//! error-free sums and products (the product by `mul_add`), Newton steps for the square root and the logarithm, and
//! argument reduction with a Taylor series for the exponential and the arctangent. Accuracy is pinned by tests against
//! identities that hold exactly (exp(ln x) = x, atan(1) = pi/4, 4 atan(1/5) - atan(1/239) = pi/4).

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Dd {
    pub hi: f64,
    pub lo: f64,
}

fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let bb = s - a;
    (s, (a - (s - bb)) + (b - bb))
}

fn quick_two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    (s, b - (s - a))
}

fn two_prod(a: f64, b: f64) -> (f64, f64) {
    let p = a * b;
    (p, a.mul_add(b, -p))
}

/// ln 2 to double-double precision.
const LN2: Dd = Dd { hi: std::f64::consts::LN_2, lo: 2.319_046_813_846_299_6e-17 };

impl Dd {
    pub const ZERO: Dd = Dd { hi: 0.0, lo: 0.0 };
    pub const ONE: Dd = Dd { hi: 1.0, lo: 0.0 };

    pub fn from(x: f64) -> Dd {
        Dd { hi: x, lo: 0.0 }
    }

    pub fn to_f64(self) -> f64 {
        self.hi + self.lo
    }

    pub fn is_zero(self) -> bool {
        self.hi == 0.0
    }

    pub fn neg(self) -> Dd {
        Dd { hi: -self.hi, lo: -self.lo }
    }

    pub fn add(self, b: Dd) -> Dd {
        let (s1, s2) = two_sum(self.hi, b.hi);
        let (t1, t2) = two_sum(self.lo, b.lo);
        let (s1, s2) = quick_two_sum(s1, s2 + t1);
        let (hi, lo) = quick_two_sum(s1, s2 + t2);
        Dd { hi, lo }
    }

    pub fn sub(self, b: Dd) -> Dd {
        self.add(b.neg())
    }

    pub fn mul(self, b: Dd) -> Dd {
        let (p1, p2) = two_prod(self.hi, b.hi);
        let p2 = p2 + (self.hi * b.lo + self.lo * b.hi);
        let (hi, lo) = quick_two_sum(p1, p2);
        Dd { hi, lo }
    }

    pub fn mul_f(self, b: f64) -> Dd {
        self.mul(Dd::from(b))
    }

    pub fn div(self, b: Dd) -> Dd {
        let q1 = self.hi / b.hi;
        let r = self.sub(b.mul_f(q1));
        let q2 = r.hi / b.hi;
        let r = r.sub(b.mul_f(q2));
        let q3 = r.hi / b.hi;
        let (q1, q2) = quick_two_sum(q1, q2);
        Dd { hi: q1, lo: q2 }.add(Dd::from(q3))
    }

    pub fn div_f(self, b: f64) -> Dd {
        self.div(Dd::from(b))
    }

    /// The square root (0 for 0): one Newton step from the double root doubles its digits.
    pub fn sqrt(self) -> Dd {
        if self.hi <= 0.0 {
            return Dd::ZERO;
        }
        let s = Dd::from(self.hi.sqrt());
        s.add(self.sub(s.mul(s)).div(s.mul_f(2.0)))
    }

    /// e^x: x = k ln 2 + r, r scaled by 2^-10, e^r - 1 by Taylor to 1e-34, brought back by ten steps of
    /// (e^r - 1) -> 2 (e^r - 1) + (e^r - 1)^2, which keep the small part's relative precision (squaring e^r itself
    /// would multiply its rounding by 1024).
    pub fn exp(self) -> Dd {
        let k = (self.hi / std::f64::consts::LN_2).round();
        let r = self.sub(LN2.mul_f(k)).mul_f(1.0 / 1024.0);
        let mut term = r;
        let mut m = r;
        for n in 2..40 {
            term = term.mul(r).div_f(n as f64);
            m = m.add(term);
            if term.hi.abs() < 1e-36 {
                break;
            }
        }
        for _ in 0..10 {
            m = m.mul_f(2.0).add(m.mul(m));
        }
        let sum = m.add(Dd::ONE);
        let scale = 2f64.powi(k as i32);
        Dd { hi: sum.hi * scale, lo: sum.lo * scale }
    }

    /// ln x (x > 0): two Newton steps x_{n+1} = x_n + a e^{-x_n} - 1 from the double logarithm.
    pub fn ln(self) -> Dd {
        let mut x = Dd::from(self.hi.ln());
        for _ in 0..2 {
            x = x.add(self.mul(x.neg().exp())).sub(Dd::ONE);
        }
        x
    }

    /// atan u: the angle halved by atan(u) = 2 atan(u / (1 + sqrt(1 + u^2))) until |u| < 0.05, then the Taylor series.
    pub fn atan(self) -> Dd {
        if self.hi < 0.0 {
            return self.neg().atan().neg();
        }
        let mut u = self;
        let mut k = 0;
        while u.hi > 0.05 {
            u = u.div(Dd::ONE.add(Dd::ONE.add(u.mul(u)).sqrt()));
            k += 1;
        }
        let u2 = u.mul(u);
        let mut term = u;
        let mut sum = u;
        let mut n = 1.0;
        loop {
            term = term.mul(u2).neg();
            n += 2.0;
            let t = term.div_f(n);
            if t.hi.abs() < 1e-34 {
                break;
            }
            sum = sum.add(t);
        }
        sum.mul_f(2f64.powi(k))
    }

    /// asinh u = ln(u + sqrt(u^2 + 1)), odd, so a negative argument cancels nothing.
    pub fn asinh(self) -> Dd {
        if self.hi < 0.0 {
            return self.neg().asinh().neg();
        }
        self.add(self.mul(self).add(Dd::ONE).sqrt()).ln()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(a: Dd, b: Dd) -> f64 {
        (a.sub(b).to_f64() / b.to_f64()).abs()
    }

    #[test]
    fn identities_hold_to_double_double_precision() {
        // pi from Machin's formula against atan(1).
        let pi4 = Dd::from(4.0).mul(Dd::ONE.div_f(5.0).atan()).sub(Dd::ONE.div_f(239.0).atan());
        assert!(rel(pi4, Dd::ONE.atan()) < 1e-30, "{pi4:?}");
        // pi itself to 32 digits: 3.14159265358979323846264338327950288.
        let pi = Dd { hi: std::f64::consts::PI, lo: 1.224_646_799_147_353_2e-16 };
        assert!(rel(pi4.mul_f(4.0), pi) < 1e-30);
        for x in [1e-6, 0.37, 1.0, 2.5, 1e5, 3.3e12] {
            let d = Dd::from(x);
            assert!(rel(d.ln().exp(), d) < 1e-30, "exp(ln {x})");
            assert!(rel(d.sqrt().mul(d.sqrt()), d) < 1e-30, "sqrt {x}");
            if x > 0.1 {
                // sinh(asinh x) = x (below 0.1 the check's own subtraction cancels)
                let a = d.asinh();
                let s = a.exp().sub(a.neg().exp()).mul_f(0.5);
                assert!(rel(s, d) < 1e-28, "asinh {x}");
            }
        }
        // A small argument: the series x - x^3/6 + 3x^5/40; ln(1 + tiny) holds the absolute error, about 1e-32.
        let x = Dd::from(1e-6);
        let series = x.sub(x.mul(x).mul(x).div_f(6.0)).add(x.mul(x).mul(x).mul(x).mul(x).mul_f(3.0 / 40.0));
        let e = x.asinh().sub(series).to_f64().abs();
        assert!(e < 1e-30, "{e}");
        assert!(rel(Dd::from(10.0).ln(), Dd::from(2.0).ln().add(Dd::from(5.0).ln())) < 1e-30);
        assert!((Dd::from(-0.5).atan().to_f64() + 0.5f64.atan()).abs() < 1e-15);
    }
}
