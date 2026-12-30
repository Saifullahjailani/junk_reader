use crate::primitives::{Issue, IssueType, Pointer};

pub fn clean_headers(headers: &[String], ptr: &Pointer) -> (Vec<String>, Vec<Issue>) {
    let originals: Vec<&str> = headers.iter().map(|f| f.trim()).collect();
    let mut names: Vec<String> = Vec::new();
    let mut issues: Vec<Issue> = Vec::new();

    for (index, original) in originals.iter().enumerate() {
        let original = original.to_string();

        // A good name
        if !original.is_empty() && !names.contains(&original) {
            names.push(original);
            continue;
        }

        let base = if original.is_empty() {
            format!("column_{}", index + 1)
        } else {
            original
        };

        let mut name = base.clone();
        let mut number = 2;
        while names.contains(&name) || originals.contains(&name.as_str()) {
            name = format!("{base}_{}", number);
            number += 1;
        }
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
