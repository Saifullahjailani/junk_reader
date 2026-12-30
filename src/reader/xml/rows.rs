use super::element::same_name;
use super::lexer::{Lexer, Token};

/// Which tag holds a row, like users > user.
#[derive(Debug, PartialEq)]
pub struct RowTag {
    pub parents: Vec<String>,
    pub name: String,
    /// True when a row can be inside another row, like a category tree.
    pub nested: bool,
}

struct Node<'a> {
    name: &'a str,
    start: usize,
    end: usize,
    children: Vec<usize>,
    parent: usize,
    /// True when it has its own closing tag.
    closed: bool,
}

impl Node<'_> {
    fn length(&self) -> usize {
        self.end - self.start
    }
}

/// Finds the tag that is repeated for every row, from the start of a file.
/// `None` when there are no tags at all.
pub fn find_row_tag(sample: &str) -> Option<RowTag> {
    let nodes = outline(sample);
    let mut parents = Vec::new();
    let mut current = 0; // the document itself

    loop {
        let children = &nodes[current].children;
        let total: usize = children.iter().map(|c| nodes[*c].length()).sum();

        // Many of the same tag: these are the rows.
        let mut names: Vec<(&str, usize, usize)> = Vec::new();
        for child in children {
            let node = &nodes[*child];
            let is_full = names.len() == 100;
            match names.iter_mut().find(|(name, ..)| *name == node.name) {
                Some((_, count, length)) => {
                    *count += 1;
                    *length += node.length();
                }
                None if !is_full => names.push((node.name, 1, node.length())),
                None => {}
            }
        }
        let repeated = names
            .iter()
            .filter(|(_, count, length)| *count > 1 && length * 2 >= total)
            .max_by_key(|(_, _, length)| *length);
        if let Some((name, ..)) = repeated {
            if current != 0 {
                parents.push(nodes[current].name.to_string());
            }
            return Some(RowTag {
                parents,
                name: name.to_string(),
                nested: is_nested(&nodes, name),
            });
        }

        // One tag that holds nearly everything is only a wrapper.
        let largest = children.iter().max_by_key(|c| nodes[**c].length());
        let wrapper = largest.filter(|c| {
            let node = &nodes[**c];
            let holds_most = children.len() == 1 || node.length() * 5 >= total * 4;
            current == 0 || (holds_most && !node.children.is_empty())
        });
        match wrapper {
            Some(child) => {
                if current != 0 {
                    parents.push(nodes[current].name.to_string());
                }
                current = *child;
            }
            None if current == 0 => return None,
            // Different tags, like <user><id/><name/></user>: a single row.
            None => {
                let name = nodes[current].name;
                return Some(RowTag {
                    parents,
                    name: name.to_string(),
                    nested: is_nested(&nodes, name),
                });
            }
        }
    }
}

fn is_nested(nodes: &[Node], name: &str) -> bool {
    nodes.iter().any(|node| {
        let parent = &nodes[node.parent];
        node.name == name && node.closed && parent.name == name && parent.closed
    })
}

/// Which tag is inside which. The first node is the document itself.
fn outline(sample: &str) -> Vec<Node<'_>> {
    let mut lexer = Lexer::new(sample, 0, true);
    let mut nodes = vec![Node {
        name: "",
        start: 0,
        end: sample.len(),
        children: Vec::new(),
        parent: 0,
        closed: false,
    }];
    let mut open = vec![0];

    loop {
        let start = lexer.pos();
        let Some(token) = lexer.next() else {
            lift_rows(&mut nodes, &open, 1);
            return nodes;
        };
        match token {
            Token::Open { name, closed, .. } => {
                let index = nodes.len();
                nodes.push(Node {
                    name,
                    start,
                    end: if closed { lexer.pos() } else { sample.len() },
                    children: Vec::new(),
                    parent: open[open.len() - 1],
                    closed,
                });
                nodes[open[open.len() - 1]].children.push(index);
                if !closed {
                    open.push(index);
                }
            }
            Token::Close(name) => {
                // Only look a few tags up, so broken files stay fast.
                let mut near = open.iter().enumerate().skip(1).rev().take(100);
                let found = near.find(|(_, node)| same_name(nodes[**node].name, name));
                let position = found.map(|(position, _)| position).or_else(|| {
                    // <usr>...</user> next to other <user> tags
                    let last = *open.last()?;
                    let siblings = &nodes[nodes[last].parent].children;
                    let is_typo = siblings
                        .iter()
                        .rev()
                        .take(100)
                        .any(|c| nodes[*c].name == name);
                    (last != 0 && is_typo).then_some(open.len() - 1)
                });
                if let Some(position) = position {
                    lift_rows(&mut nodes, &open, position + 1);
                    nodes[open[position]].closed = true;
                    for node in open.drain(position..) {
                        nodes[node].end = nodes[node].end.min(lexer.pos());
                    }
                }
            }
            _ => {}
        }
    }
}

/// A tag that was never closed seems to hold all rows after it. This moves
/// them back to the tag that already has rows with the same name.
fn lift_rows(nodes: &mut [Node], open: &[usize], from: usize) {
    for position in (from.max(1)..open.len()).rev() {
        let broken = open[position];
        let Some(&first) = nodes[broken].children.first() else {
            continue;
        };
        // <users><user><id>1</id><user>...</user>: the first row was not closed.
        let parent = nodes[broken].parent;
        let same = |c: &usize| nodes[*c].closed && nodes[*c].name == nodes[broken].name;
        let next_row = nodes[broken].children.iter().position(same);
        if let Some(index) = next_row.filter(|index| *index > 0 && parent != 0) {
            let rows = nodes[broken].children.split_off(index);
            nodes[broken].end = nodes[rows[0]].start;
            for row in &rows {
                nodes[*row].parent = parent;
            }
            nodes[parent].children.extend(rows);
            continue;
        }

        let holder = open[..position].iter().rev().take(20).find(|holder| {
            let known = nodes[**holder].children.iter().take(100);
            let mut known = known.filter(|c| nodes[**c].closed);
            known.any(|known| {
                let mut inside = nodes[broken].children.iter().take(100);
                inside.any(|c| nodes[*c].closed && nodes[*c].name == nodes[*known].name)
            })
        });
        if let Some(&holder) = holder {
            let rows = std::mem::take(&mut nodes[broken].children);
            nodes[broken].end = nodes[first].start;
            for row in &rows {
                nodes[*row].parent = holder;
            }
            nodes[holder].children.extend(rows);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> Option<String> {
        find_row_tag(text).map(|tag| {
            let mut names = tag.parents;
            names.push(tag.name);
            names.join(".")
        })
    }

    #[test]
    fn finds_the_repeated_tag() {
        for (text, expected) in [
            ("<users><user/><user/></users>", "users.user"),
            ("<user><id>1</id></user>\n<user><id>2</id></user>", "user"),
            (
                "<rss><channel><title>x</title><item><a>1</a></item><item><a>2</a></item></channel></rss>",
                "rss.channel.item",
            ),
            (
                "<os><o><i>1</i><i>2</i><i>3</i></o><o><i>4</i><i>5</i></o></os>",
                "os.o",
            ),
            // One broken tag must not hide the others.
            ("<users><user/><foo><user/><user/></users>", "users.user"),
            ("<users><user/><usr></user><user/><user/>", "users.user"),
            (
                "<users><user><id>1</id><user><id>2</id></user><user><id>3</id></user></users>",
                "users.user",
            ),
            // The sample ends early.
            ("<users><user><id>1</id></user><user><id>2", "users.user"),
        ] {
            assert_eq!(name(text).unwrap(), expected, "{text}");
        }
    }

    #[test]
    fn a_single_row() {
        let text = "<a><users><user><id>1</id><name>x</name></user></users></a>";
        assert_eq!(name(text).unwrap(), "a.users.user");
        assert_eq!(
            name("<user><id>1</id><name>x</name></user>").unwrap(),
            "user"
        );
        assert_eq!(name("hello"), None);
    }
}
