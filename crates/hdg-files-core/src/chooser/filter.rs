//! Filtres de fichiers du portail : motifs et types MIME.

use glib::{Variant, VariantTy};

use super::{MAX_LABEL, clean_text};

/// Règles lues par filtre. Certaines applications regroupent des centaines de formats.
const MAX_RULES: usize = 500;
/// Longueur d'un motif ou d'un type, en octets. Une règle plus longue est ignorée.
const MAX_RULE: usize = 256;

#[derive(Debug, Clone, PartialEq)]
pub struct Filter {
    /// Nom affichable, nettoyé.
    pub name: String,
    rules: Vec<Rule>,
    /// Forme reçue, à rendre telle quelle à l'application.
    pub raw: Variant,
}

#[derive(Debug, Clone, PartialEq)]
enum Rule {
    Glob(Vec<Token>),
    Mime(String),
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    One,
    Many,
    Char(char),
    Class { negated: bool, ranges: Vec<(char, char)> },
}

impl Filter {
    /// Lit un `(sa(us))`. Les règles inconnues sont ignorées ; un filtre sans règle l'est aussi.
    pub(super) fn parse(raw: &Variant) -> Option<Self> {
        if raw.type_() != VariantTy::new("(sa(us))").ok()? {
            return None;
        }
        let name = clean_text(raw.child_value(0).str()?, MAX_LABEL);
        let rules: Vec<Rule> = raw
            .child_value(1)
            .iter()
            .take(MAX_RULES)
            .filter_map(|rule| rule.get::<(u32, String)>())
            .filter(|(_, text)| !text.is_empty() && text.len() <= MAX_RULE)
            .filter_map(|(kind, text)| match kind {
                0 => Some(Rule::Glob(compile(&text))),
                1 => Some(Rule::Mime(text)),
                _ => None,
            })
            .collect();
        if rules.is_empty() {
            return None;
        }
        let name = if name.is_empty() { "Filtre sans nom".to_owned() } else { name };
        Some(Self { name, rules, raw: raw.clone() })
    }

    pub fn matches(&self, name: &str, content_type: &str) -> bool {
        self.rules.iter().any(|rule| match rule {
            Rule::Glob(tokens) => matches(tokens, name),
            Rule::Mime(wanted) => is_type(content_type, wanted),
        })
    }
}

fn is_type(content_type: &str, wanted: &str) -> bool {
    if wanted == "*" || wanted == "*/*" {
        return true;
    }
    // `image/*` : la comparaison directe évite de dépendre des alias, qui changent de famille.
    if let Some(family) = wanted.strip_suffix("/*")
        && content_type.split_once('/').is_some_and(|(f, _)| f.eq_ignore_ascii_case(family))
    {
        return true;
    }
    content_type == wanted || gio::content_type_is_a(content_type, wanted)
}

/// Traduit un motif de shell : `*`, `?`, `[a-z]`, `[!a]` et `\` pour un caractère littéral.
fn compile(pattern: &str) -> Vec<Token> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut tokens = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' => {
                if tokens.last() != Some(&Token::Many) {
                    tokens.push(Token::Many);
                }
            }
            '?' => tokens.push(Token::One),
            '\\' if i + 1 < chars.len() => {
                i += 1;
                tokens.push(Token::Char(chars[i]));
            }
            '[' => match class(&chars[i + 1..]) {
                Some((token, length)) => {
                    tokens.push(token);
                    i += length;
                }
                None => tokens.push(Token::Char('[')),
            },
            c => tokens.push(Token::Char(c)),
        }
        i += 1;
    }
    tokens
}

/// Lit une classe après son `[`. Renvoie aussi le nombre de caractères lus, `]` compris.
fn class(chars: &[char]) -> Option<(Token, usize)> {
    let negated = matches!(chars.first(), Some('!' | '^'));
    let start = usize::from(negated);
    // Un `]` placé en premier fait partie de la classe.
    let end = start + 1 + chars.get(start + 1..)?.iter().position(|c| *c == ']')?;
    let body = &chars[start..end];
    let mut ranges = Vec::new();
    let mut i = 0;
    while i < body.len() {
        if i + 2 < body.len() && body[i + 1] == '-' {
            ranges.push((body[i], body[i + 2]));
            i += 3;
        } else {
            ranges.push((body[i], body[i]));
            i += 1;
        }
    }
    Some((Token::Class { negated, ranges }, end + 1))
}

/// Le motif vient d'une application non fiable : on ne revient qu'à la dernière étoile, ce qui
/// borne le temps au produit des longueurs, là où une version récursive serait exponentielle.
fn matches(tokens: &[Token], name: &str) -> bool {
    let name: Vec<char> = name.chars().collect();
    let (mut t, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        let one = match tokens.get(t) {
            Some(Token::Many) => {
                star = Some((t, n));
                t += 1;
                continue;
            }
            Some(Token::One) => true,
            Some(Token::Char(c)) => *c == name[n],
            Some(Token::Class { negated, ranges }) => {
                ranges.iter().any(|(a, b)| (*a..=*b).contains(&name[n])) != *negated
            }
            None => false,
        };
        if one {
            t += 1;
            n += 1;
        } else if let Some((star_token, star_name)) = star {
            t = star_token + 1;
            n = star_name + 1;
            star = Some((star_token, n));
        } else {
            return false;
        }
    }
    tokens[t..].iter().all(|token| *token == Token::Many)
}

#[cfg(test)]
mod tests {
    use glib::variant::ToVariant;

    use super::*;

    fn glob(pattern: &str, name: &str) -> bool {
        matches(&compile(pattern), name)
    }

    #[test]
    fn globs_follow_the_shell() {
        for (pattern, name) in [
            ("*", ""),
            ("*.txt", "a.txt"),
            ("*.[pP][nN][gG]", "photo.PnG"),
            ("a?c", "aéc"),
            ("*.tar.*", "x.tar.gz"),
            ("[!a-c]x", "dx"),
            ("\\*.c", "*.c"),
            ("[]]", "]"),
            ("[ab", "[ab"),
            ("**a**", "bab"),
        ] {
            assert!(glob(pattern, name), "{pattern} devrait accepter {name}");
        }
        for (pattern, name) in
            [("*.txt", "a.TXT"), ("*.txt", "a.txt.gz"), ("[!a-c]x", "bx"), ("?", ""), ("", "a")]
        {
            assert!(!glob(pattern, name), "{pattern} ne devrait pas accepter {name}");
        }
    }

    #[test]
    fn hostile_globs_stay_fast() {
        let pattern = "*a".repeat(120) + "b";
        let start = std::time::Instant::now();
        assert!(!glob(&pattern, &"a".repeat(255)));
        assert!(start.elapsed().as_millis() < 500);
    }

    #[test]
    fn types_accept_families_and_parents() {
        assert!(is_type("image/png", "image/png"));
        assert!(is_type("image/png", "image/*"));
        assert!(is_type("text/markdown", "text/plain"));
        assert!(is_type("video/mp4", "*/*"));
        assert!(!is_type("video/mp4", "image/*"));
    }

    #[test]
    fn unusable_filters_are_dropped() {
        let filter = |rules: Vec<(u32, &str)>| Filter::parse(&("Nom", rules).to_variant());
        assert!(filter(vec![(0, "*.a"), (7, "inconnu")]).unwrap().matches("x.a", ""));
        assert_eq!(filter(vec![(7, "inconnu"), (0, "")]), None);
        assert_eq!(filter(vec![(0, &"a".repeat(MAX_RULE + 1))]), None);
        assert_eq!(Filter::parse(&"texte".to_variant()), None);
    }
}
