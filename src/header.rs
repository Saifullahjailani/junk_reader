use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

use crate::hidden::clean_text;
use crate::primitives::{Issue, IssueType, Pointer};

pub fn clean_headers(headers: &[String], ptr: &Pointer) -> (Vec<String>, Vec<Issue>) {
    let originals: Vec<Cow<str>> = headers.iter().map(|name| clean_text(name)).collect();
    let taken: HashSet<&str> = originals.iter().map(|name| name.as_ref()).collect();
    let mut used: HashSet<String> = HashSet::new();
    let mut next_number: HashMap<String, usize> = HashMap::new();
    let mut names: Vec<String> = Vec::new();
    let mut issues: Vec<Issue> = Vec::new();

    for (index, original) in originals.iter().enumerate() {
        let original = original.to_string();
        if original != headers[index].trim() {
            issues.push(Issue::new(
                IssueType::HIDDEN,
                ptr.clone(),
                format!(
                    "removed hidden characters in the name of column {}",
                    index + 1
                ),
                headers[index].clone(),
            ));
        }

        // A good name
        if !original.is_empty() && used.insert(original.clone()) {
            names.push(original);
            continue;
        }

        let base = if original.is_empty() {
            format!("column_{}", index + 1)
        } else {
            original
        };

        let mut name = base.clone();
        // Continue from the last number, so many repeated names stay fast.
        let number = next_number.entry(base.clone()).or_insert(2);
        while used.contains(&name) || taken.contains(name.as_str()) {
            name = format!("{base}_{number}");
            *number += 1;
        }
        used.insert(name.clone());
        issues.push(Issue::new(
            IssueType::HEADER,
            ptr.clone(),
            format!("renamed column {} to {name}", index + 1),
            headers[index].clone(),
        ));
        names.push(name);
    }
    (names, issues)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(headers: &[&str]) -> (Vec<String>, Vec<Issue>) {
        let headers: Vec<String> = headers.iter().map(|header| header.to_string()).collect();
        clean_headers(&headers, &Pointer::new("users", 1))
    }

    #[test]
    fn good_headers_are_only_trimmed() {
        let (names, issues) = clean(&["id", " name "]);
        assert_eq!(names, ["id", "name"]);
        assert!(issues.is_empty());
    }

    #[test]
    fn repeated_headers_get_a_number() {
        let (names, issues) = clean(&["email", "email", "email"]);
        assert_eq!(names, ["email", "email_2", "email_3"]);
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].issue_type, IssueType::HEADER);
    }

    #[test]
    fn hidden_characters_are_removed() {
        let (names, issues) = clean(&["\u{FEFF}id", "name"]);
        assert_eq!(names, ["id", "name"]);
        assert_eq!(issues[0].issue_type, IssueType::HIDDEN);
    }

    #[test]
    fn many_repeated_headers_are_fast() {
        let (names, _) = clean(&["a"; 20_000]);
        assert_eq!(names[19_999], "a_20000");
    }

    #[test]
    fn blank_headers_get_a_name() {
        let (names, issues) = clean(&["id", " "]);
        assert_eq!(names, ["id", "column_2"]);
        assert_eq!(issues.len(), 1);
    }

    #[test]
    fn new_names_never_replace_real_ones() {
        let (names, _) = clean(&["email", "email", "email_2"]);
        assert_eq!(names, ["email", "email_3", "email_2"]);
    }
}
