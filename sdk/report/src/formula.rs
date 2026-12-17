//! Excel 公式的小型解析/求值引擎（跨导出格式通用）。
//!
//! 支持常用聚合与标量函数、四则/乘方/百分号/比较/连接、单元格与区域引用、
//! 同一工作表内引用。不认识的函数或语法会**报错**，而不是悄悄给一个错的
//! 缓存值。写文件时同时写公式和这里算出的缓存结果，所以导出后任何读者
//! （calamine / 其它导出格式）立刻能拿到算好的数。

use std::collections::{HashMap, HashSet};

use crate::model::RenderedSheet;
use crate::value::CellValue;

#[derive(Clone, Debug, PartialEq)]
pub struct RefPart {
    pub sheet: Option<String>,
    pub col: u32,
    pub row: u32,
}

/// 一个引用或区域（`A1` 或 `A1:B2`，可带 `Sheet!` 前缀）。
#[derive(Clone, Debug, PartialEq)]
pub struct RefPiece {
    pub sheet: Option<String>,
    pub start: RefPart,
    pub end: Option<RefPart>,
    /// 匹配结束后的字节下标。
    pub end_index: usize,
}

/// 在 `s[i..]` 处尝试解析一个引用/区域。不是引用时返回 None。
pub(crate) fn scan_ref_piece(s: &str, i: usize) -> Option<RefPiece> {
    let bytes = s.as_bytes();
    if i >= bytes.len() {
        return None;
    }
    let first = bytes[i];
    if !(first.is_ascii_alphabetic() || first == b'$' || first == b'\'') {
        return None;
    }
    let (sheet, pos) = parse_sheet_prefix(s, i)?;
    let (col, row, end) = parse_cell_ref(s, pos)?;
    let after = bytes.get(end).copied();
    if let Some(b) = after {
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'$' || b == b'(' {
            return None;
        }
    }
    let start = RefPart {
        sheet: sheet.clone(),
        col,
        row,
    };
    if bytes.get(end) == Some(&b':') {
        if let Some((col2, row2, end2)) = parse_qualified_cell_ref(s, end + 1) {
            let after2 = bytes.get(end2).copied();
            if let Some(b) = after2 {
                if b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'$' || b == b'(' {
                    return None;
                }
            }
            return Some(RefPiece {
                sheet,
                start,
                end: Some(RefPart {
                    sheet: None,
                    col: col2,
                    row: row2,
                }),
                end_index: end2,
            });
        }
    }
    Some(RefPiece {
        sheet,
        start,
        end: None,
        end_index: end,
    })
}

fn parse_sheet_prefix(s: &str, i: usize) -> Option<(Option<String>, usize)> {
    let bytes = s.as_bytes();
    if bytes[i] == b'\'' {
        let mut pos = i + 1;
        let mut name = String::new();
        loop {
            if pos >= bytes.len() {
                return None;
            }
            if bytes[pos] == b'\'' {
                if bytes.get(pos + 1) == Some(&b'\'') {
                    name.push('\'');
                    pos += 2;
                    continue;
                }
                pos += 1;
                break;
            }
            let ch = s[pos..].chars().next()?;
            name.push(ch);
            pos += ch.len_utf8();
        }
        if bytes.get(pos) != Some(&b'!') {
            return None;
        }
        return Some((Some(name), pos + 1));
    }
    // 不带引号的表名：字母/数字/_/. 后跟 '!'
    let mut pos = i;
    while pos < bytes.len()
        && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'_' || bytes[pos] == b'.')
    {
        pos += 1;
    }
    if pos > i && bytes.get(pos) == Some(&b'!') {
        return Some((Some(s[i..pos].to_string()), pos + 1));
    }
    Some((None, i))
}

fn parse_qualified_cell_ref(s: &str, i: usize) -> Option<(u32, u32, usize)> {
    let (_, pos) = parse_sheet_prefix(s, i)?;
    parse_cell_ref(s, pos)
}

/// 解析 `$A$1` 这种单元格引用；返回 (0 基列, 0 基行, 结束下标)。
fn parse_cell_ref(s: &str, i: usize) -> Option<(u32, u32, usize)> {
    let bytes = s.as_bytes();
    let mut pos = i;
    if bytes.get(pos) == Some(&b'$') {
        pos += 1;
    }
    let letters_start = pos;
    while pos < bytes.len() && bytes[pos].is_ascii_alphabetic() {
        pos += 1;
    }
    let letters = &s[letters_start..pos];
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    if bytes.get(pos) == Some(&b'$') {
        pos += 1;
    }
    let digits_start = pos;
    while pos < bytes.len() && bytes[pos].is_ascii_digit() {
        pos += 1;
    }
    if pos == digits_start {
        return None;
    }
    let digits = &s[digits_start..pos];
    let row_number: u32 = digits.parse().ok()?;
    if row_number == 0 || row_number > 1_048_576 {
        return None;
    }
    let mut col_number: u32 = 0;
    for ch in letters.bytes() {
        col_number = col_number * 26 + (ch.to_ascii_uppercase() - b'A' + 1) as u32;
    }
    if col_number == 0 || col_number > 16_384 {
        return None;
    }
    Some((col_number - 1, row_number - 1, pos))
}

pub fn column_letters(mut col: usize) -> String {
    col += 1;
    let mut out = String::new();
    while col > 0 {
        let rem = (col - 1) % 26;
        out.insert(0, (b'A' + rem as u8) as char);
        col = (col - 1) / 26;
    }
    out
}

pub fn cell_name(row: usize, col: usize) -> String {
    format!("{}{}", column_letters(col), row + 1)
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    Text(String),
    Bool(bool),
    Ident(String),
    Ref {
        sheet: Option<String>,
        col: u32,
        row: u32,
    },
    Range {
        sheet: Option<String>,
        c0: u32,
        r0: u32,
        c1: u32,
        r1: u32,
    },
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    Amp,
    Percent,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    LParen,
    RParen,
    Comma,
}

#[derive(Clone, Debug)]
enum Expr {
    Number(f64),
    Text(String),
    Bool(bool),
    Ref {
        col: u32,
        row: u32,
    },
    Range {
        c0: u32,
        r0: u32,
        c1: u32,
        r1: u32,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Call {
        name: String,
        args: Vec<Expr>,
    },
}

#[derive(Clone, Copy, Debug)]
enum UnaryOp {
    Plus,
    Minus,
    Percent,
}

#[derive(Clone, Copy, Debug)]
enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let b = bytes[pos];
        if b.is_ascii_whitespace() {
            pos += 1;
            continue;
        }
        if b == b'"' {
            let mut value = String::new();
            pos += 1;
            loop {
                if pos >= bytes.len() {
                    return Err("公式里的字符串没有闭合".to_string());
                }
                if bytes[pos] == b'"' {
                    if bytes.get(pos + 1) == Some(&b'"') {
                        value.push('"');
                        pos += 2;
                        continue;
                    }
                    pos += 1;
                    break;
                }
                let ch = text[pos..].chars().next().expect("valid char");
                value.push(ch);
                pos += ch.len_utf8();
            }
            tokens.push(Token::Text(value));
            continue;
        }
        if b.is_ascii_digit()
            || (b == b'.' && bytes.get(pos + 1).is_some_and(|c| c.is_ascii_digit()))
        {
            let start = pos;
            while pos < bytes.len() && (bytes[pos].is_ascii_digit() || bytes[pos] == b'.') {
                pos += 1;
            }
            if pos < bytes.len() && (bytes[pos] == b'e' || bytes[pos] == b'E') {
                let exp_start = pos;
                pos += 1;
                if pos < bytes.len() && (bytes[pos] == b'+' || bytes[pos] == b'-') {
                    pos += 1;
                }
                let digits_start = pos;
                while pos < bytes.len() && bytes[pos].is_ascii_digit() {
                    pos += 1;
                }
                if pos == digits_start {
                    pos = exp_start;
                }
            }
            let number: f64 = text[start..pos]
                .parse()
                .map_err(|_| format!("公式里的数字解析失败：{}", &text[start..pos]))?;
            tokens.push(Token::Number(number));
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' || b == b'$' || b == b'\'' {
            if let Some(piece) = scan_ref_piece(text, pos) {
                match (piece.end, piece.sheet.clone()) {
                    (None, sheet) => tokens.push(Token::Ref {
                        sheet,
                        col: piece.start.col,
                        row: piece.start.row,
                    }),
                    (Some(end), sheet) => tokens.push(Token::Range {
                        sheet,
                        c0: piece.start.col.min(end.col),
                        r0: piece.start.row.min(end.row),
                        c1: piece.start.col.max(end.col),
                        r1: piece.start.row.max(end.row),
                    }),
                }
                pos = piece.end_index;
                continue;
            }
            if b == b'$' || b == b'\'' {
                return Err(format!(
                    "公式里无法解析的引用：{}",
                    text[pos..].chars().take(12).collect::<String>()
                ));
            }
            let start = pos;
            while pos < bytes.len()
                && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'_' || bytes[pos] == b'.')
            {
                pos += 1;
            }
            let word = &text[start..pos];
            if word.eq_ignore_ascii_case("TRUE") {
                tokens.push(Token::Bool(true));
            } else if word.eq_ignore_ascii_case("FALSE") {
                tokens.push(Token::Bool(false));
            } else {
                tokens.push(Token::Ident(word.to_string()));
            }
            continue;
        }
        let two = bytes.get(pos..pos + 2);
        match b {
            b'+' => tokens.push(Token::Plus),
            b'-' => tokens.push(Token::Minus),
            b'*' => tokens.push(Token::Star),
            b'/' => tokens.push(Token::Slash),
            b'^' => tokens.push(Token::Caret),
            b'&' => tokens.push(Token::Amp),
            b'%' => tokens.push(Token::Percent),
            b'(' => tokens.push(Token::LParen),
            b')' => tokens.push(Token::RParen),
            b',' => tokens.push(Token::Comma),
            b'=' => tokens.push(Token::Eq),
            b'<' => match two {
                Some(b"<=") => {
                    tokens.push(Token::Le);
                    pos += 1;
                }
                Some(b"<>") => {
                    tokens.push(Token::Ne);
                    pos += 1;
                }
                _ => tokens.push(Token::Lt),
            },
            b'>' => match two {
                Some(b">=") => {
                    tokens.push(Token::Ge);
                    pos += 1;
                }
                _ => tokens.push(Token::Gt),
            },
            other => return Err(format!("公式里有不支持的字符：{:?}", other as char)),
        }
        pos += 1;
    }
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    sheet: String,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.pos).cloned();
        if token.is_some() {
            self.pos += 1;
        }
        token
    }

    fn parse(&mut self) -> Result<Expr, String> {
        let expr = self.parse_compare()?;
        if self.pos < self.tokens.len() {
            return Err(format!(
                "公式里有多余的内容（第 {} 个 token 附近）",
                self.pos + 1
            ));
        }
        Ok(expr)
    }

    fn parse_compare(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_concat()?;
        loop {
            let op = match self.peek() {
                Some(Token::Eq) => BinOp::Eq,
                Some(Token::Ne) => BinOp::Ne,
                Some(Token::Lt) => BinOp::Lt,
                Some(Token::Gt) => BinOp::Gt,
                Some(Token::Le) => BinOp::Le,
                Some(Token::Ge) => BinOp::Ge,
                _ => break,
            };
            self.pos += 1;
            let right = self.parse_concat()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_concat(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_additive()?;
        while matches!(self.peek(), Some(Token::Amp)) {
            self.pos += 1;
            let right = self.parse_additive()?;
            left = Expr::Binary {
                op: BinOp::Concat,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_additive(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let op = match self.peek() {
                Some(Token::Plus) => BinOp::Add,
                Some(Token::Minus) => BinOp::Sub,
                _ => break,
            };
            self.pos += 1;
            let right = self.parse_multiplicative()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_power()?;
        loop {
            let op = match self.peek() {
                Some(Token::Star) => BinOp::Mul,
                Some(Token::Slash) => BinOp::Div,
                _ => break,
            };
            self.pos += 1;
            let right = self.parse_power()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_power(&mut self) -> Result<Expr, String> {
        let left = self.parse_unary()?;
        if matches!(self.peek(), Some(Token::Caret)) {
            self.pos += 1;
            let right = self.parse_power()?;
            return Ok(Expr::Binary {
                op: BinOp::Pow,
                left: Box::new(left),
                right: Box::new(right),
            });
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        match self.peek() {
            Some(Token::Plus) => {
                self.pos += 1;
                Ok(Expr::Unary {
                    op: UnaryOp::Plus,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            Some(Token::Minus) => {
                self.pos += 1;
                Ok(Expr::Unary {
                    op: UnaryOp::Minus,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            _ => self.parse_postfix(),
        }
    }

    fn parse_postfix(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_primary()?;
        while matches!(self.peek(), Some(Token::Percent)) {
            self.pos += 1;
            expr = Expr::Unary {
                op: UnaryOp::Percent,
                expr: Box::new(expr),
            };
        }
        Ok(expr)
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        match self.next() {
            Some(Token::Number(number)) => Ok(Expr::Number(number)),
            Some(Token::Text(text)) => Ok(Expr::Text(text)),
            Some(Token::Bool(boolean)) => Ok(Expr::Bool(boolean)),
            Some(Token::Ref { sheet, col, row }) => {
                self.check_sheet(sheet.as_deref())?;
                Ok(Expr::Ref { col, row })
            }
            Some(Token::Range {
                sheet,
                c0,
                r0,
                c1,
                r1,
            }) => {
                self.check_sheet(sheet.as_deref())?;
                Ok(Expr::Range { c0, r0, c1, r1 })
            }
            Some(Token::Ident(name)) => {
                if matches!(self.peek(), Some(Token::LParen)) {
                    self.pos += 1;
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some(Token::RParen)) {
                        loop {
                            args.push(self.parse_compare()?);
                            match self.peek() {
                                Some(Token::Comma) => {
                                    self.pos += 1;
                                }
                                Some(Token::RParen) => break,
                                _ => return Err(format!("公式函数 {name} 的括号或参数没有闭合")),
                            }
                        }
                    }
                    if !matches!(self.next(), Some(Token::RParen)) {
                        return Err(format!("公式函数 {name} 缺少右括号"));
                    }
                    Ok(Expr::Call {
                        name: name.to_ascii_uppercase(),
                        args,
                    })
                } else {
                    Err(format!("公式里无法识别的名字：{name}"))
                }
            }
            Some(Token::LParen) => {
                let expr = self.parse_compare()?;
                if !matches!(self.next(), Some(Token::RParen)) {
                    return Err("公式里括号没有闭合".to_string());
                }
                Ok(expr)
            }
            Some(other) => Err(format!("公式里出现了意外的符号：{other:?}")),
            None => Err("公式不完整".to_string()),
        }
    }

    fn check_sheet(&self, sheet: Option<&str>) -> Result<(), String> {
        if let Some(sheet) = sheet {
            if !sheet.eq_ignore_ascii_case(&self.sheet) {
                return Err(format!(
                    "不支持跨工作表引用：{sheet}!（当前工作表是 {}）",
                    self.sheet
                ));
            }
        }
        Ok(())
    }
}

/// 解析一格公式。返回的 AST 不携带表名（同表引用已校验）。
pub fn parse_formula(formula: &str, sheet_name: &str) -> Result<(), String> {
    parse_ast(formula, sheet_name).map(|_| ())
}

fn parse_ast(formula: &str, sheet_name: &str) -> Result<Expr, String> {
    let trimmed = formula.trim();
    let body = trimmed.strip_prefix('=').unwrap_or(trimmed);
    let tokens = tokenize(body)?;
    if tokens.is_empty() {
        return Err("公式是空的".to_string());
    }
    let mut parser = Parser {
        tokens,
        pos: 0,
        sheet: sheet_name.to_string(),
    };
    parser.parse()
}

/// 求值整张表里所有公式格，把算好的结果写回 `cell.value`；公式串保留在
/// `cell.formula` 里。遇到不支持的函数/语法/循环引用返回错误。
pub fn evaluate_sheet(sheet: &mut RenderedSheet) -> Result<(), String> {
    let coordinates: Vec<(usize, usize)> = sheet
        .rows
        .iter()
        .enumerate()
        .flat_map(|(row_index, row)| {
            row.cells
                .iter()
                .filter(|(_, cell)| cell.formula.is_some())
                .map(move |(col, _)| (row_index, *col))
        })
        .collect();
    let mut evaluator = Evaluator {
        sheet,
        memo: HashMap::new(),
        visiting: HashSet::new(),
    };
    for (row, col) in coordinates {
        evaluator.eval_cell(row, col)?;
    }
    Ok(())
}

struct Evaluator<'a> {
    sheet: &'a mut RenderedSheet,
    memo: HashMap<(usize, usize), CellValue>,
    visiting: HashSet<(usize, usize)>,
}

impl<'a> Evaluator<'a> {
    fn eval_cell(&mut self, row: usize, col: usize) -> Result<CellValue, String> {
        if let Some(value) = self.memo.get(&(row, col)) {
            return Ok(value.clone());
        }
        let Some(cell) = self
            .sheet
            .rows
            .get(row)
            .and_then(|item| item.cells.get(&col))
        else {
            return Ok(CellValue::Empty);
        };
        let formula = cell.formula.clone();
        let Some(formula) = formula else {
            return Ok(cell.value.clone());
        };
        if !self.visiting.insert((row, col)) {
            return Err(format!("公式循环引用：{}", cell_name(row, col)));
        }
        let ast = match parse_ast(&formula, &self.sheet.name) {
            Ok(ast) => ast,
            Err(error) => {
                self.visiting.remove(&(row, col));
                return Err(format!(
                    "{} 的公式 {formula:?} 无效：{error}",
                    cell_name(row, col)
                ));
            }
        };
        let value = match self.eval_expr(&ast) {
            Ok(value) => value,
            Err(error) => {
                self.visiting.remove(&(row, col));
                return Err(format!(
                    "{} 的公式 {formula:?} 求值失败：{error}",
                    cell_name(row, col)
                ));
            }
        };
        self.visiting.remove(&(row, col));
        self.memo.insert((row, col), value.clone());
        if let Some(cell) = self
            .sheet
            .rows
            .get_mut(row)
            .and_then(|item| item.cells.get_mut(&col))
        {
            cell.value = value.clone();
        }
        Ok(value)
    }

    fn eval_expr(&mut self, expr: &Expr) -> Result<CellValue, String> {
        match expr {
            Expr::Number(number) => Ok(CellValue::Number(*number)),
            Expr::Text(text) => Ok(CellValue::Text(text.clone())),
            Expr::Bool(boolean) => Ok(CellValue::Bool(*boolean)),
            Expr::Ref { col, row } => self.eval_cell(*row as usize, *col as usize),
            Expr::Range { .. } => Err("区域引用不能直接当单个值用".to_string()),
            Expr::Unary { op, expr } => {
                let value = self.eval_expr(expr)?;
                if let CellValue::Error(error) = value {
                    return Ok(CellValue::Error(error));
                }
                let number = value
                    .to_number()
                    .ok_or_else(|| "值不能转成数字".to_string())?;
                Ok(CellValue::Number(match op {
                    UnaryOp::Plus => number,
                    UnaryOp::Minus => -number,
                    UnaryOp::Percent => number / 100.0,
                }))
            }
            Expr::Binary { op, left, right } => {
                if matches!(op, BinOp::Concat) {
                    let left = self.eval_expr(left)?;
                    let right = self.eval_expr(right)?;
                    return Ok(CellValue::Text(format!(
                        "{}{}",
                        left.to_text(),
                        right.to_text()
                    )));
                }
                let left = self.eval_expr(left)?;
                if let CellValue::Error(error) = left {
                    return Ok(CellValue::Error(error));
                }
                let right = self.eval_expr(right)?;
                if let CellValue::Error(error) = right {
                    return Ok(CellValue::Error(error));
                }
                Ok(eval_binary(*op, left, right))
            }
            Expr::Call { name, args } => self.eval_call(name, args),
        }
    }

    fn eval_arg_values(&mut self, expr: &Expr) -> Result<Vec<CellValue>, String> {
        match expr {
            Expr::Range { c0, r0, c1, r1 } => {
                let mut values = Vec::new();
                for row in *r0..=*r1 {
                    for col in *c0..=*c1 {
                        values.push(self.eval_cell(row as usize, col as usize)?);
                    }
                }
                Ok(values)
            }
            Expr::Ref { .. } => Ok(vec![self.eval_expr(expr)?]),
            other => Ok(vec![self.eval_expr(other)?]),
        }
    }

    fn eval_call(&mut self, name: &str, args: &[Expr]) -> Result<CellValue, String> {
        match name {
            "IF" => {
                if args.len() < 2 || args.len() > 3 {
                    return Err("IF 需要 2 或 3 个参数".to_string());
                }
                let condition = self.eval_expr(&args[0])?;
                if let CellValue::Error(error) = condition {
                    return Ok(CellValue::Error(error));
                }
                if condition.truthy() {
                    self.eval_expr(&args[1])
                } else if args.len() == 3 {
                    self.eval_expr(&args[2])
                } else {
                    Ok(CellValue::Bool(false))
                }
            }
            "SUM" | "AVERAGE" | "COUNT" | "COUNTA" | "MIN" | "MAX" => {
                let mut values = Vec::new();
                for arg in args {
                    values.extend(self.eval_arg_values(arg)?);
                }
                for value in &values {
                    if let CellValue::Error(error) = value {
                        return Ok(CellValue::Error(error.clone()));
                    }
                }
                let numbers: Vec<f64> = values.iter().filter_map(CellValue::to_number).collect();
                match name {
                    "SUM" => Ok(CellValue::Number(numbers.iter().sum())),
                    "AVERAGE" => {
                        if numbers.is_empty() {
                            Ok(CellValue::Error("#DIV/0!".to_string()))
                        } else {
                            Ok(CellValue::Number(
                                numbers.iter().sum::<f64>() / numbers.len() as f64,
                            ))
                        }
                    }
                    "COUNT" => Ok(CellValue::Number(numbers.len() as f64)),
                    "COUNTA" => Ok(CellValue::Number(
                        values.iter().filter(|value| !value.is_empty()).count() as f64,
                    )),
                    "MIN" => Ok(CellValue::Number(
                        numbers.iter().cloned().fold(f64::INFINITY, f64::min),
                    ))
                    .map(|value| match value {
                        CellValue::Number(number) if number.is_infinite() => CellValue::Number(0.0),
                        other => other,
                    }),
                    "MAX" => Ok(CellValue::Number(
                        numbers.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
                    ))
                    .map(|value| match value {
                        CellValue::Number(number) if number.is_infinite() => CellValue::Number(0.0),
                        other => other,
                    }),
                    _ => unreachable!(),
                }
            }
            "ROUND" | "ABS" | "INT" => {
                let values: Vec<CellValue> = args
                    .iter()
                    .map(|arg| self.eval_expr(arg))
                    .collect::<Result<_, _>>()?;
                let Some(first) = values.first() else {
                    return Err(format!("{name} 至少需要 1 个参数"));
                };
                if let CellValue::Error(error) = first {
                    return Ok(CellValue::Error(error.clone()));
                }
                let number = first
                    .to_number()
                    .ok_or_else(|| format!("{name} 的参数不能转成数字"))?;
                match name {
                    "ABS" => Ok(CellValue::Number(number.abs())),
                    "INT" => Ok(CellValue::Number(number.floor())),
                    "ROUND" => {
                        let digits = values
                            .get(1)
                            .map(CellValue::to_number)
                            .flatten()
                            .unwrap_or(0.0) as i32;
                        let factor = 10f64.powi(digits);
                        Ok(CellValue::Number((number * factor).round() / factor))
                    }
                    _ => unreachable!(),
                }
            }
            "AND" | "OR" => {
                let mut values = Vec::new();
                for arg in args {
                    values.extend(self.eval_arg_values(arg)?);
                }
                for value in &values {
                    if let CellValue::Error(error) = value {
                        return Ok(CellValue::Error(error.clone()));
                    }
                }
                let result = if name == "AND" {
                    values.iter().all(|value| value.truthy())
                } else {
                    values.iter().any(|value| value.truthy())
                };
                Ok(CellValue::Bool(result))
            }
            "NOT" => {
                if args.len() != 1 {
                    return Err("NOT 需要 1 个参数".to_string());
                }
                let value = self.eval_expr(&args[0])?;
                if let CellValue::Error(error) = value {
                    return Ok(CellValue::Error(error));
                }
                Ok(CellValue::Bool(!value.truthy()))
            }
            "CONCAT" | "CONCATENATE" => {
                let mut text = String::new();
                for arg in args {
                    for value in self.eval_arg_values(arg)? {
                        if let CellValue::Error(error) = value {
                            return Ok(CellValue::Error(error));
                        }
                        text.push_str(&value.to_text());
                    }
                }
                Ok(CellValue::Text(text))
            }
            "LEN" | "LOWER" | "UPPER" | "TRIM" => {
                if args.len() != 1 {
                    return Err(format!("{name} 需要 1 个参数"));
                }
                let value = self.eval_expr(&args[0])?;
                if let CellValue::Error(error) = value {
                    return Ok(CellValue::Error(error));
                }
                let text = value.to_text();
                Ok(CellValue::Text(match name {
                    "LEN" => return Ok(CellValue::Number(text.chars().count() as f64)),
                    "LOWER" => text.to_lowercase(),
                    "UPPER" => text.to_uppercase(),
                    "TRIM" => text.trim().to_string(),
                    _ => unreachable!(),
                }))
            }
            "LEFT" | "RIGHT" => {
                if args.is_empty() || args.len() > 2 {
                    return Err(format!("{name} 需要 1 或 2 个参数"));
                }
                let value = self.eval_expr(&args[0])?;
                if let CellValue::Error(error) = value {
                    return Ok(CellValue::Error(error));
                }
                let count = if args.len() == 2 {
                    let value = self.eval_expr(&args[1])?;
                    value
                        .to_number()
                        .ok_or_else(|| format!("{name} 的个数参数不能转成数字"))?
                        .max(0.0) as usize
                } else {
                    1
                };
                let text = value.to_text();
                let chars: Vec<char> = text.chars().collect();
                let count = count.min(chars.len());
                let slice = if name == "LEFT" {
                    chars[..count].iter().collect::<String>()
                } else {
                    chars[chars.len() - count..].iter().collect::<String>()
                };
                Ok(CellValue::Text(slice))
            }
            other => Err(format!("不支持的公式函数：{other}")),
        }
    }
}

fn eval_binary(op: BinOp, left: CellValue, right: CellValue) -> CellValue {
    if let CellValue::Error(error) = left {
        return CellValue::Error(error);
    }
    if let CellValue::Error(error) = right {
        return CellValue::Error(error);
    }
    match op {
        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Pow => {
            let Some(a) = left.to_number() else {
                return CellValue::Error("#VALUE!".to_string());
            };
            let Some(b) = right.to_number() else {
                return CellValue::Error("#VALUE!".to_string());
            };
            let result = match op {
                BinOp::Add => a + b,
                BinOp::Sub => a - b,
                BinOp::Mul => a * b,
                BinOp::Div => {
                    if b == 0.0 {
                        return CellValue::Error("#DIV/0!".to_string());
                    }
                    a / b
                }
                BinOp::Pow => a.powf(b),
                _ => unreachable!(),
            };
            CellValue::Number(result)
        }
        BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => {
            let ordering = match (left.to_number(), right.to_number()) {
                (Some(a), Some(b)) => a.partial_cmp(&b),
                _ => left
                    .to_text()
                    .to_lowercase()
                    .partial_cmp(&right.to_text().to_lowercase()),
            };
            let result = match ordering {
                Some(order) => match op {
                    BinOp::Eq => order == std::cmp::Ordering::Equal,
                    BinOp::Ne => order != std::cmp::Ordering::Equal,
                    BinOp::Lt => order == std::cmp::Ordering::Less,
                    BinOp::Gt => order == std::cmp::Ordering::Greater,
                    BinOp::Le => order != std::cmp::Ordering::Greater,
                    BinOp::Ge => order != std::cmp::Ordering::Less,
                    _ => unreachable!(),
                },
                None => false,
            };
            CellValue::Bool(result)
        }
        BinOp::Concat => CellValue::Text(format!("{}{}", left.to_text(), right.to_text())),
    }
}
