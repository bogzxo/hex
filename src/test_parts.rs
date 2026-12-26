//! A test of many cases as several tests. They run at the same time, and each has its own minute.

/// One of the parts of such a test.
#[derive(Clone, Copy)]
pub(crate) struct Part {
    pub at: usize,
    pub of: usize,
}

impl Part {
    /// Whether this part takes a case. Each case belongs to exactly one of them.
    pub fn has(self, case: usize) -> bool {
        case % self.of == self.at
    }
}

/// Makes a test for each part and gives its [`Part`] to the function that goes through the cases.
macro_rules! in_parts {
    ($name:ident, $test:expr, $($part:ident)+) => {
        mod $name {
            #[allow(unused_imports)]
            use super::*;

            const PARTS: &[&str] = &[$(stringify!($part)),+];

            $(
                #[test]
                fn $part() {
                    let at = PARTS.iter().position(|part| *part == stringify!($part)).expect("one of them");
                    let test: fn(crate::test_parts::Part) = $test;
                    test(crate::test_parts::Part { at, of: PARTS.len() });
                }
            )+
        }
    };
}
pub(crate) use in_parts;

#[test]
fn every_case_is_in_one_part() {
    for case in 0..20 {
        assert_eq!((0..6).filter(|at| Part { at: *at, of: 6 }.has(case)).count(), 1);
    }
}
