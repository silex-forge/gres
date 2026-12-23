//! Licences SPDX : analyse d'une expression et question « le copyleft
//! est-il imposé ? ».
//!
//! Grammaire reconnue : `ou := et ("OR" et)*`, `et := atome ("AND" atome)*`,
//! `atome := "(" ou ")" | identifiant ["WITH" identifiant]`. Les mots-clés
//! sont en majuscules, comme dans la norme. L'expression est une donnée
//! hostile : longueur, nombre de mots et profondeur sont bornés.

/// Longueur maximale d'une expression, en octets.
pub const MAX_BYTES: usize = 160;
/// Nombre maximal de mots (identifiants, mots-clés, parenthèses).
const MAX_TOKENS: usize = 64;
/// Profondeur maximale de parenthèses.
const MAX_DEPTH: usize = 8;

/// Une expression SPDX.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    /// Un identifiant de licence.
    Id(String),
    /// Les deux côtés s'appliquent.
    And(Box<Expr>, Box<Expr>),
    /// Au choix.
    Or(Box<Expr>, Box<Expr>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Open,
    Close,
    And,
    Or,
    With,
    Id(String),
}

fn is_id_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-' | ':')
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let mut word = String::new();
    let flush = |word: &mut String, tokens: &mut Vec<Token>| {
        if !word.is_empty() {
            tokens.push(match word.as_str() {
                "AND" => Token::And,
                "OR" => Token::Or,
                "WITH" => Token::With,
                _ => Token::Id(core::mem::take(word)),
            });
            word.clear();
        }
    };
    for c in text.chars() {
        if c == '(' || c == ')' {
            flush(&mut word, &mut tokens);
            tokens.push(if c == '(' { Token::Open } else { Token::Close });
        } else if c == ' ' {
            flush(&mut word, &mut tokens);
        } else if is_id_char(c) {
            word.push(c);
        } else {
            return Err(format!("caractère {c:?} interdit dans une licence SPDX"));
        }
        if tokens.len() > MAX_TOKENS {
            return Err(format!(
                "expression trop longue (plus de {MAX_TOKENS} mots)"
            ));
        }
    }
    flush(&mut word, &mut tokens);
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn bump(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        self.at = self.at.saturating_add(1);
        token
    }

    fn or(&mut self, depth: usize) -> Result<Expr, String> {
        let mut left = self.and(depth)?;
        while self.peek() == Some(&Token::Or) {
            self.bump();
            let right = self.and(depth)?;
            left = Expr::Or(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn and(&mut self, depth: usize) -> Result<Expr, String> {
        let mut left = self.atom(depth)?;
        while self.peek() == Some(&Token::And) {
            self.bump();
            let right = self.atom(depth)?;
            left = Expr::And(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn atom(&mut self, depth: usize) -> Result<Expr, String> {
        match self.bump() {
            Some(Token::Open) => {
                if depth >= MAX_DEPTH {
                    return Err(format!("plus de {MAX_DEPTH} niveaux de parenthèses"));
                }
                let inner = self.or(depth.saturating_add(1))?;
                match self.bump() {
                    Some(Token::Close) => Ok(inner),
                    _ => Err("parenthèse fermante attendue".into()),
                }
            }
            Some(Token::Id(id)) => {
                if self.peek() == Some(&Token::With) {
                    self.bump();
                    if !matches!(self.bump(), Some(Token::Id(_))) {
                        return Err("exception attendue après WITH".into());
                    }
                }
                Ok(Expr::Id(id))
            }
            Some(other) => Err(format!("identifiant de licence attendu, trouvé {other:?}")),
            None => Err("identifiant de licence attendu, expression finie".into()),
        }
    }
}

/// Analyse une expression.
///
/// # Errors
///
/// Un message clair si l'expression est vide, mal formée ou trop grande.
pub fn parse(text: &str) -> Result<Expr, String> {
    if text.len() > MAX_BYTES {
        return Err(format!("expression de plus de {MAX_BYTES} octets"));
    }
    let tokens = tokenize(text)?;
    if tokens.is_empty() {
        return Err("expression vide".into());
    }
    let mut parser = Parser { tokens, at: 0 };
    let expr = parser.or(0)?;
    if parser.at < parser.tokens.len() {
        return Err("reste de texte après l'expression".into());
    }
    Ok(expr)
}

/// Vrai si l'identifiant est de la famille GPL, LGPL ou AGPL (avec ses
/// suffixes `-only`, `-or-later` et `+`).
#[must_use]
pub fn is_copyleft_id(id: &str) -> bool {
    ["GPL-", "LGPL-", "AGPL-"]
        .iter()
        .any(|prefix| id.starts_with(prefix))
}

/// Vrai si l'expression ne laisse aucune alternative permissive : un `OR`
/// dont un côté est permissif se prend de ce côté-là, un `AND` impose les
/// deux.
#[must_use]
pub fn forces_copyleft(expr: &Expr) -> bool {
    match expr {
        Expr::Id(id) => is_copyleft_id(id),
        Expr::And(a, b) => forces_copyleft(a) || forces_copyleft(b),
        Expr::Or(a, b) => forces_copyleft(a) && forces_copyleft(b),
    }
}
