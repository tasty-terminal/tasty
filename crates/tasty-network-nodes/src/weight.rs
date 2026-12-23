//! 머신 고르기의 가중치 식과 맡겨 볼 순서.
//!
//! 식은 숫자, `{이름.필드}` 변수, `+ - * /`, 괄호로만 이뤄진다. 필드는 이름 붙인 한도와 예산의
//! `value`(지금 쓰는 양)·`limit`(한도), 풀의 `total`(요소 수)·`free`(빈 요소 수)다. 없는 변수가 있거나
//! 0으로 나누면 그 머신의 값은 계산할 수 없다.

use std::collections::BTreeMap;

/// 식의 길이 상한(바이트).
pub const MAX_WEIGHT_BYTES: usize = 1024;
/// 괄호를 겹칠 수 있는 깊이.
const MAX_NESTING: usize = 32;
const FIELDS: [&str; 4] = ["value", "limit", "total", "free"];

/// 해석한 가중치 식.
#[derive(Debug, Clone, PartialEq)]
pub struct Weight(Expr);

#[derive(Debug, Clone, PartialEq)]
enum Expr {
    Number(f64),
    Variable(String),
    Join(Box<Expr>, Op, Box<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
}

impl Weight {
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > MAX_WEIGHT_BYTES {
            return Err(format!(
                "the formula is longer than {MAX_WEIGHT_BYTES} bytes"
            ));
        }
        let mut reader = Reader { text, at: 0 };
        let expr = reader.sum(0)?;
        match reader.peek() {
            None => Ok(Self(expr)),
            Some(found) => Err(format!("unexpected {found:?} at byte {}", reader.at)),
        }
    }

    /// 한 머신의 변수 값으로 계산한다. 계산할 수 없으면 없다.
    pub fn of(&self, values: &BTreeMap<String, f64>) -> Option<f64> {
        self.0.of(values).filter(|weight| weight.is_finite())
    }
}

impl Expr {
    fn of(&self, values: &BTreeMap<String, f64>) -> Option<f64> {
        match self {
            Self::Number(number) => Some(*number),
            Self::Variable(name) => values.get(name).copied(),
            Self::Join(left, op, right) => {
                let (left, right) = (left.of(values)?, right.of(values)?);
                match op {
                    Op::Add => Some(left + right),
                    Op::Sub => Some(left - right),
                    Op::Mul => Some(left * right),
                    Op::Div => (right != 0.0).then(|| left / right),
                }
            }
        }
    }
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl Reader<'_> {
    /// 빈칸을 건너뛴 다음 글자.
    fn peek(&mut self) -> Option<char> {
        let rest = &self.text[self.at..];
        self.at += rest.len() - rest.trim_start().len();
        self.text[self.at..].chars().next()
    }

    fn take(&mut self, wanted: char) -> bool {
        let found = self.peek() == Some(wanted);
        if found {
            self.at += wanted.len_utf8();
        }
        found
    }

    fn sum(&mut self, depth: usize) -> Result<Expr, String> {
        let mut left = self.product(depth)?;
        loop {
            let op = if self.take('+') {
                Op::Add
            } else if self.take('-') {
                Op::Sub
            } else {
                return Ok(left);
            };
            left = Expr::Join(Box::new(left), op, Box::new(self.product(depth)?));
        }
    }

    fn product(&mut self, depth: usize) -> Result<Expr, String> {
        let mut left = self.value(depth)?;
        loop {
            let op = if self.take('*') {
                Op::Mul
            } else if self.take('/') {
                Op::Div
            } else {
                return Ok(left);
            };
            left = Expr::Join(Box::new(left), op, Box::new(self.value(depth)?));
        }
    }

    fn value(&mut self, depth: usize) -> Result<Expr, String> {
        if self.take('(') {
            if depth == MAX_NESTING {
                return Err(format!("parentheses nest deeper than {MAX_NESTING}"));
            }
            let inner = self.sum(depth + 1)?;
            return if self.take(')') {
                Ok(inner)
            } else {
                Err(format!("')' is missing at byte {}", self.at))
            };
        }
        if self.take('{') {
            let rest = &self.text[self.at..];
            let end = rest
                .find('}')
                .ok_or_else(|| format!("'}}' is missing after byte {}", self.at))?;
            let name = rest[..end].trim();
            let known = name
                .rsplit_once('.')
                .is_some_and(|(owner, field)| !owner.is_empty() && FIELDS.contains(&field));
            if !known {
                return Err(format!(
                    "{{{name}}} is not a variable: write {{name.field}} with the field value, limit, \
                     total or free"
                ));
            }
            self.at += end + 1;
            return Ok(Expr::Variable(name.to_string()));
        }
        let Some(first) = self.peek() else {
            return Err("a number, a variable or '(' is missing at the end".to_string());
        };
        let rest = &self.text[self.at..];
        let end = rest
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(rest.len());
        let number = rest[..end]
            .parse()
            .map_err(|_| format!("unexpected {first:?} at byte {}", self.at))?;
        self.at += end;
        Ok(Expr::Number(number))
    }
}

/// 맡겨 볼 순서(자리 번호). 가중치가 큰 머신이 먼저고, 같으면 `draw`로 뽑는다. 계산할 수 없는 머신은
/// 가중치가 있는 머신 뒤에서 `draw`로 뽑는다. 식이 없으면 모두 계산할 수 없는 것과 같아 추첨이 된다.
///
/// `draw(n)`은 0부터 `n - 1`까지의 수 하나를 준다.
pub fn order(weights: &[Option<f64>], draw: &mut dyn FnMut(usize) -> usize) -> Vec<usize> {
    let mut left: Vec<usize> = (0..weights.len()).collect();
    let mut order = Vec::with_capacity(left.len());
    while !left.is_empty() {
        let best = left
            .iter()
            .filter_map(|at| weights[*at])
            .max_by(f64::total_cmp);
        let tied: Vec<usize> = (0..left.len())
            .filter(|place| weights[left[*place]] == best)
            .collect();
        let drawn = tied[draw(tied.len()).min(tied.len() - 1)];
        order.push(left.remove(drawn));
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(all: &[(&str, f64)]) -> BTreeMap<String, f64> {
        all.iter().map(|(k, v)| ((*k).to_string(), *v)).collect()
    }

    fn of(text: &str, all: &[(&str, f64)]) -> Option<f64> {
        Weight::parse(text).unwrap().of(&values(all))
    }

    #[test]
    fn a_formula_follows_the_usual_precedence() {
        assert_eq!(of("1 + 2 * 3", &[]), Some(7.0));
        assert_eq!(of("(1 + 2) * 3", &[]), Some(9.0));
        assert_eq!(of("8 - 2 - 1", &[]), Some(5.0));
        assert_eq!(of(" 8/2/2 ", &[]), Some(2.0));
        let cpu = [("cpu.value", 2.0), ("cpu.limit", 8.0)];
        assert_eq!(of("1 - {cpu.value} / {cpu.limit}", &cpu), Some(0.75));
        assert_eq!(
            of("{ my-pool.free }*0.5", &[("my-pool.free", 3.0)]),
            Some(1.5)
        );
    }

    #[test]
    fn a_missing_variable_and_a_division_by_zero_cannot_be_computed() {
        assert_eq!(of("{cpu.value} + 1", &[]), None);
        assert_eq!(of("1 / {cpu.limit}", &[("cpu.limit", 0.0)]), None);
    }

    #[test]
    fn anything_else_is_refused() {
        for bad in [
            "",
            "1 +",
            "-1",
            "(1",
            "1)",
            "1 2",
            "cpu.value",
            "{cpu}",
            "{.value}",
            "{cpu.used}",
            "{cpu.value",
            "1.2.3",
            "2 ^ 3",
            "가",
        ] {
            assert!(Weight::parse(bad).is_err(), "{bad:?}");
        }
        let nested = |depth: usize| format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
        assert!(Weight::parse(&nested(MAX_NESTING)).is_ok());
        assert!(Weight::parse(&nested(MAX_NESTING + 1)).is_err());
        assert!(Weight::parse(&"1".repeat(MAX_WEIGHT_BYTES + 1)).is_err());
    }

    #[test]
    fn without_weights_the_draw_decides() {
        let weights = [None, None, None];
        assert_eq!(order(&weights, &mut |_| 0), [0, 1, 2]);
        assert_eq!(order(&weights, &mut |n| n - 1), [2, 1, 0]);
        assert_eq!(order(&[], &mut |_| 0), Vec::<usize>::new());
    }

    #[test]
    fn the_largest_weight_comes_first_and_equal_ones_are_drawn() {
        let weights = [Some(0.2), Some(0.9), Some(0.9), Some(0.5)];
        assert_eq!(order(&weights, &mut |_| 0), [1, 2, 3, 0]);
        assert_eq!(order(&weights, &mut |n| n - 1), [2, 1, 3, 0]);
    }

    #[test]
    fn a_machine_without_a_weight_comes_after_every_machine_with_one() {
        let weights = [None, Some(-5.0), None];
        assert_eq!(order(&weights, &mut |_| 0), [1, 0, 2]);
        assert_eq!(order(&weights, &mut |n| n - 1), [1, 2, 0]);
    }
}
