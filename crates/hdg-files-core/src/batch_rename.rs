//! Renommage par lot : calcul des nouveaux noms et détection des problèmes avant d'agir.

use std::collections::{HashMap, HashSet};

use crate::names;

#[derive(Debug, Clone)]
pub enum Rule {
    /// Modèle avec `{nom}`, `{n}`, `{nn}`, `{nnn}` et `{date}` ; l'extension est conservée.
    Template {
        pattern: String,
        start: u32,
    },
    Replace {
        find: String,
        with: String,
    },
    Case(Case),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    Lower,
    Upper,
    /// Première lettre de chaque mot en majuscule.
    Title,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub name: String,
    pub is_dir: bool,
    /// Date Unix de modification, pour `{date}`.
    pub modified: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub name: String,
    pub problem: Option<&'static str>,
}

/// Nouveaux noms, dans l'ordre de `items`. `others` contient les noms voisins non sélectionnés.
pub fn preview(items: &[Item], rule: &Rule, others: &HashSet<String>) -> Vec<Preview> {
    let names: Vec<String> =
        items.iter().enumerate().map(|(i, item)| apply(item, rule, i)).collect();
    let mut uses: HashMap<&str, u32> = HashMap::new();
    for name in &names {
        *uses.entry(name).or_default() += 1;
    }
    names
        .iter()
        .map(|name| {
            let problem = names::problem(name).or_else(|| {
                if uses[name.as_str()] > 1 {
                    Some("Plusieurs éléments auraient ce nom.")
                } else if others.contains(name) {
                    Some("Un autre élément porte déjà ce nom.")
                } else {
                    None
                }
            });
            Preview { name: name.clone(), problem }
        })
        .collect()
}

fn apply(item: &Item, rule: &Rule, index: usize) -> String {
    let (stem, ext) =
        if item.is_dir { (item.name.as_str(), "") } else { names::split_extension(&item.name) };
    match rule {
        Rule::Template { pattern, start } => {
            format!(
                "{}{ext}",
                expand(pattern, stem, start.saturating_add(index as u32), item.modified)
            )
        }
        Rule::Replace { find, .. } if find.is_empty() => item.name.clone(),
        Rule::Replace { find, with } => item.name.replace(find.as_str(), with),
        Rule::Case(case) => {
            let stem = match case {
                Case::Lower => stem.to_lowercase(),
                Case::Upper => stem.to_uppercase(),
                Case::Title => title_case(stem),
            };
            format!("{stem}{ext}")
        }
    }
}

/// Remplace les marqueurs en un seul passage : un nom contenant `{n}` n'est pas réinterprété.
fn expand(pattern: &str, stem: &str, number: u32, modified: i64) -> String {
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        let Some(close) = rest.find('}') else { break };
        match &rest[1..close] {
            "nom" => out.push_str(stem),
            "n" => out.push_str(&number.to_string()),
            "nn" => out.push_str(&format!("{number:02}")),
            "nnn" => out.push_str(&format!("{number:03}")),
            "date" => {
                let date = glib::DateTime::from_unix_local(modified)
                    .and_then(|d| d.format("%Y-%m-%d"))
                    .unwrap_or_default();
                out.push_str(&date);
            }
            _ => out.push_str(&rest[..=close]),
        }
        rest = &rest[close + 1..];
    }
    out + rest
}

fn title_case(text: &str) -> String {
    let mut start = true;
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if start {
            out.extend(c.to_uppercase());
        } else {
            out.extend(c.to_lowercase());
        }
        start = !c.is_alphanumeric() && c != '\'' && c != '’';
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(names: &[&str]) -> Vec<Item> {
        names.iter().map(|n| Item { name: (*n).into(), is_dir: false, modified: 0 }).collect()
    }

    fn renamed(names: &[&str], rule: &Rule) -> Vec<String> {
        preview(&items(names), rule, &HashSet::new()).into_iter().map(|p| p.name).collect()
    }

    #[test]
    fn template_keeps_extension_and_is_single_pass() {
        let rule = Rule::Template { pattern: "Vacances {nn} {nom} {x}".into(), start: 9 };
        assert_eq!(
            renamed(&["a.jpg", "{n}.tar.gz"], &rule),
            ["Vacances 09 a {x}.jpg", "Vacances 10 {n} {x}.tar.gz"]
        );
    }

    #[test]
    fn replace_and_case() {
        let rule = Rule::Replace { find: "IMG_".into(), with: "photo-".into() };
        assert_eq!(renamed(&["IMG_1.JPG"], &rule), ["photo-1.JPG"]);
        assert_eq!(
            renamed(&["l'été à PARIS.TXT"], &Rule::Case(Case::Title)),
            ["L'été À Paris.TXT"]
        );
    }

    #[test]
    fn reports_collisions() {
        let others = HashSet::from(["x.txt".to_owned()]);
        let rule = Rule::Template { pattern: "x".into(), start: 1 };
        assert!(preview(&items(&["a.txt"]), &rule, &others)[0].problem.is_some());
        let both = preview(&items(&["a.md", "b.md"]), &rule, &others);
        assert!(both.iter().all(|p| p.problem.is_some()));
    }
}
