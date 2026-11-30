//! Yimi 表达式解析。
//!
//! 支持：
//!
//! - `+ - * /`、括号、小数、一元正负号；`×`/`÷` 等价于 `*`/`/`。
//! - `%`：后面跟操作数时是取模（`5 % 2`），否则是百分号（`50%` = `0.5`）。
//!   因此 `200 + 10%` 是 `200.1`，不是“加百分之十”。
//! - `^` 幂运算（右结合）。
//! - 常量 `pi`/`π`/`e`；函数 `sqrt`、`abs`、`sin`、`cos`、`tan`、`asin`、
//!   `acos`、`atan`、`ln`、`log`（可选底数）、`exp`、`floor`、`ceil`、
//!   `round`、`min`、`max`。
//!
//! 解析失败、除零、非有限结果统一返回 `None`；调用方负责显示“无法计算”。
//! 许可证：MIT。

/// 计算表达式；失败返回 `None`。
pub fn evaluate(input: &str) -> Option<f64> {
    let tokens = tokenize(input)?;
    let mut parser = Parser { tokens, pos: 0 };
    let value = parser.expr()?;
    if parser.pos != parser.tokens.len() || !value.is_finite() {
        return None;
    }
    Some(value)
}

/// 把结果格式化成人类可读的字符串（整数不带 `.0`）。
pub fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        let text = format!("{value:.10}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    Open,
    Close,
    Comma,
}

fn tokenize(input: &str) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            ' ' | '\t' | '\n' | '\r' => {}
            '+' => tokens.push(Token::Plus),
            '-' => tokens.push(Token::Minus),
            '*' | '×' => tokens.push(Token::Star),
            '/' | '÷' => tokens.push(Token::Slash),
            '%' => tokens.push(Token::Percent),
            '^' => tokens.push(Token::Caret),
            '(' => tokens.push(Token::Open),
            ')' => tokens.push(Token::Close),
            ',' => tokens.push(Token::Comma),
            '0'..='9' | '.' => {
                let mut text = String::new();
                text.push(ch);
                while let Some(next) = chars.peek() {
                    if next.is_ascii_digit() || *next == '.' {
                        text.push(*next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                tokens.push(Token::Number(text.parse().ok()?));
            }
            ch if ch.is_alphabetic() || ch == '_' => {
                let mut text = String::new();
                text.push(ch);
                while let Some(next) = chars.peek() {
                    if next.is_alphanumeric() || *next == '_' {
                        text.push(*next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                tokens.push(Token::Ident(text));
            }
            _ => return None,
        }
    }
    if tokens.is_empty() {
        None
    } else {
        Some(tokens)
    }
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn peek_at(&self, offset: usize) -> Option<&Token> {
        self.tokens.get(self.pos + offset)
    }

    fn expr(&mut self) -> Option<f64> {
        let mut value = self.term()?;
        while let Some(token) = self.peek() {
            match token {
                Token::Plus => {
                    self.pos += 1;
                    value += self.term()?;
                }
                Token::Minus => {
                    self.pos += 1;
                    value -= self.term()?;
                }
                _ => break,
            }
        }
        Some(value)
    }

    fn term(&mut self) -> Option<f64> {
        let mut value = self.unary()?;
        loop {
            match self.peek() {
                Some(Token::Star) => {
                    self.pos += 1;
                    value *= self.unary()?;
                }
                Some(Token::Slash) => {
                    self.pos += 1;
                    let divisor = self.unary()?;
                    if divisor == 0.0 {
                        return None;
                    }
                    value /= divisor;
                }
                Some(Token::Percent) => {
                    // 后面还能开始一个操作数才是取模；否则百分号已在 postfix 里消费。
                    self.pos += 1;
                    let divisor = self.unary()?;
                    if divisor == 0.0 {
                        return None;
                    }
                    value %= divisor;
                }
                _ => break,
            }
        }
        Some(value)
    }

    fn unary(&mut self) -> Option<f64> {
        match self.peek()? {
            Token::Minus => {
                self.pos += 1;
                Some(-self.unary()?)
            }
            Token::Plus => {
                self.pos += 1;
                self.unary()
            }
            _ => self.power(),
        }
    }

    fn power(&mut self) -> Option<f64> {
        let base = self.postfix()?;
        if matches!(self.peek(), Some(Token::Caret)) {
            self.pos += 1;
            let exponent = self.unary()?;
            let value = base.powf(exponent);
            if value.is_finite() {
                Some(value)
            } else {
                None
            }
        } else {
            Some(base)
        }
    }

    fn postfix(&mut self) -> Option<f64> {
        let mut value = self.primary()?;
        while matches!(self.peek(), Some(Token::Percent)) && !self.next_starts_operand() {
            self.pos += 1;
            value /= 100.0;
        }
        Some(value)
    }

    fn next_starts_operand(&self) -> bool {
        matches!(
            self.peek_at(1),
            Some(Token::Number(_)) | Some(Token::Ident(_)) | Some(Token::Open)
        )
    }

    fn primary(&mut self) -> Option<f64> {
        match self.peek()?.clone() {
            Token::Number(value) => {
                self.pos += 1;
                Some(value)
            }
            Token::Ident(name) => {
                self.pos += 1;
                if matches!(self.peek(), Some(Token::Open)) {
                    self.pos += 1;
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some(Token::Close)) {
                        loop {
                            args.push(self.expr()?);
                            if matches!(self.peek(), Some(Token::Comma)) {
                                self.pos += 1;
                                continue;
                            }
                            break;
                        }
                    }
                    if !matches!(self.peek(), Some(Token::Close)) {
                        return None;
                    }
                    self.pos += 1;
                    apply_function(&name, &args)
                } else {
                    constant(&name)
                }
            }
            Token::Open => {
                self.pos += 1;
                let value = self.expr()?;
                if matches!(self.peek(), Some(Token::Close)) {
                    self.pos += 1;
                    Some(value)
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

fn constant(name: &str) -> Option<f64> {
    match name.to_ascii_lowercase().as_str() {
        "pi" | "π" => Some(std::f64::consts::PI),
        "e" => Some(std::f64::consts::E),
        _ => None,
    }
}

fn apply_function(name: &str, args: &[f64]) -> Option<f64> {
    let unary = |function: fn(f64) -> f64| -> Option<f64> {
        if args.len() != 1 {
            return None;
        }
        let value = function(args[0]);
        if value.is_finite() {
            Some(value)
        } else {
            None
        }
    };

    match name.to_ascii_lowercase().as_str() {
        "sqrt" => unary(f64::sqrt),
        "abs" => unary(f64::abs),
        "sin" => unary(f64::sin),
        "cos" => unary(f64::cos),
        "tan" => unary(f64::tan),
        "asin" => unary(f64::asin),
        "acos" => unary(f64::acos),
        "atan" => unary(f64::atan),
        "ln" => unary(f64::ln),
        "exp" => unary(f64::exp),
        "floor" => unary(f64::floor),
        "ceil" => unary(f64::ceil),
        "round" => unary(f64::round),
        "log" => match args {
            [value] => {
                let result = value.log10();
                result.is_finite().then_some(result)
            }
            [value, base] if *base > 0.0 && *base != 1.0 => {
                let result = value.log(*base);
                result.is_finite().then_some(result)
            }
            _ => None,
        },
        "min" => {
            if args.is_empty() {
                None
            } else {
                Some(args.iter().copied().fold(f64::INFINITY, f64::min))
            }
        }
        "max" => {
            if args.is_empty() {
                None
            } else {
                Some(args.iter().copied().fold(f64::NEG_INFINITY, f64::max))
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculator_follows_precedence() {
        assert_eq!(evaluate("2 + 3 * 4"), Some(14.0));
        assert_eq!(evaluate("(2 + 3) * 4"), Some(20.0));
        assert_eq!(evaluate("10 / 4"), Some(2.5));
        assert_eq!(evaluate("-3 + 1"), Some(-2.0));
        assert_eq!(evaluate("2^3^2"), Some(512.0));
        assert_eq!(evaluate("-2^2"), Some(-4.0));
        assert_eq!(evaluate("5 × 6 ÷ 3"), Some(10.0));
    }

    #[test]
    fn calculator_rejects_garbage_and_division_by_zero() {
        assert_eq!(evaluate(""), None);
        assert_eq!(evaluate("1 +"), None);
        assert_eq!(evaluate("hello"), None);
        assert_eq!(evaluate("1 / 0"), None);
        assert_eq!(evaluate("1 % 0"), None);
        assert_eq!(evaluate("sqrt(-1)"), None);
    }

    #[test]
    fn calculator_supports_functions_and_constants() {
        assert_eq!(evaluate("sqrt(9)"), Some(3.0));
        assert_eq!(evaluate("log(100)"), Some(2.0));
        assert!((evaluate("sin(pi / 2)").unwrap() - 1.0).abs() < 1e-12);
        assert_eq!(evaluate("min(3, 2, 8)"), Some(2.0));
        assert_eq!(evaluate("max(3, 2, 8)"), Some(8.0));
        assert_eq!(evaluate("round(2.6)"), Some(3.0));
        assert_eq!(evaluate("abs(-7)"), Some(7.0));
        assert_eq!(evaluate("π"), Some(std::f64::consts::PI));
    }

    #[test]
    fn percent_is_postfix_unless_followed_by_an_operand() {
        assert_eq!(evaluate("50%"), Some(0.5));
        assert_eq!(evaluate("200 * 10%"), Some(20.0));
        assert_eq!(evaluate("5 % 2"), Some(1.0));
        assert_eq!(evaluate("(5 + 5) % 3"), Some(1.0));
        // 纯 postfix 语义：不是“200 加 10%”。
        assert_eq!(evaluate("200 + 10%"), Some(200.1));
    }

    #[test]
    fn number_formatting_trims_zeros() {
        assert_eq!(format_number(42.0), "42");
        assert_eq!(format_number(2.5), "2.5");
        assert_eq!(format_number(1.0 / 3.0), "0.3333333333");
        assert_eq!(format_number(-0.0), "0");
    }
}
