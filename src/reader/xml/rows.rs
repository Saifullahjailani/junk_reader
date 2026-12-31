use super::element::same_name;
use super::lexer::{Lexer, Token};

/// Tags inside more tags than this are not searched for lists.
const MAX_DEPTH: usize = 20;
/// A tag that comes more often than this is a row, and not only around rows.
const MAX_WRAPPERS: usize = 20;

/// Where the rows are, from the start of a file.
#[derive(Debug, PartialEq)]
pub enum Rows {
    /// Most of the file is one list.
    Tag(RowTag),
    /// Several lists are inside these tags.
    Lists(Vec<String>),
}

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
    has_attributes: bool,
    /// The tag around it was closed first.
    broken: bool,
}

impl Node<'_> {
    fn length(&self) -> usize {
        self.end - self.start
    }

    /// True when it can be a row, and is not only a value like <page>1</page>
    fn has_parts(&self) -> bool {
        self.has_attributes || !self.children.is_empty()
    }
}

/// Finds the tag that is repeated for every row, from the start of a file.
/// `None` when there are no tags at all.
pub fn find_rows(sample: &str) -> Option<Rows> {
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
            .filter(|(name, ..)| !only_wraps(&nodes, children, name, 0))
            .max_by_key(|(_, _, length)| *length);
        if let Some((name, ..)) = repeated {
            if current != 0 {
                parents.push(nodes[current].name.to_string());
            }
            return Some(Rows::Tag(RowTag {
                parents,
                name: name.to_string(),
                nested: is_nested(&nodes, name),
            }));
        }

        // One tag that holds nearly everything is only a wrapper.
        let largest = children.iter().max_by_key(|c| nodes[**c].length());
        let wrapper = largest.filter(|c| {
            let node = &nodes[**c];
            let holds_most = children.len() == 1 || node.length() * 5 >= total * 4;
            current == 0 || (holds_most && !node.children.is_empty())
        });
        if holds_lists(&nodes, current) {
            if current != 0 {
                parents.push(nodes[current].name.to_string());
            }
            return Some(Rows::Lists(parents));
        }
        match wrapper {
            Some(child) => {
                if current != 0 {
                    parents.push(nodes[current].name.to_string());
                    if holds_next_row(&nodes, *child) {
                        return Some(Rows::Lists(parents));
                    }
                }
                current = *child;
            }
            None if current == 0 => return None,
            // Different tags, like <user><id/><name/></user>: a single row.
            None => {
                let name = nodes[current].name;
                return Some(Rows::Tag(RowTag {
                    parents,
                    name: name.to_string(),
                    nested: is_nested(&nodes, name),
                }));
            }
        }
    }
}

/// True when nearly everything in a tag is in several lists.
fn holds_lists(nodes: &[Node], current: usize) -> bool {
    let children = &nodes[current].children;
    let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
    for child in children {
        let name = nodes[*child].name;
        let is_full = groups.len() == 100;
        match groups.iter_mut().find(|(known, _)| *known == name) {
            Some((_, tags)) => tags.push(*child),
            None if !is_full => groups.push((name, vec![*child])),
            None => {}
        }
    }

    let mut paths: Vec<Vec<String>> = Vec::new();
    let mut length = 0;
    let mut repeats = false;
    let mut again = false; // <users>...</users> <users>...</users>
    for (name, tags) in &groups {
        let has_parts = tags.iter().any(|tag| nodes[*tag].has_parts());
        let same = has_parts && tags.len() > 1;
        let wraps = same && only_wraps(nodes, tags, name, 0);
        if same && !wraps {
            repeats = true;
            length += tags.iter().map(|tag| nodes[*tag].length()).sum::<usize>();
            paths.push(vec![name.to_string()]);
            continue;
        }
        if !has_parts {
            continue;
        }
        for tag in tags {
            if let Some(list) = list_in(nodes, *tag, 0) {
                again |= wraps;
                repeats |= list.repeats;
                length += nodes[*tag].length();
                if !paths.contains(&list.path) {
                    paths.push(list.path);
                }
            }
        }
    }
    let total: usize = children.iter().map(|c| nodes[*c].length()).sum();
    repeats && (again || paths.len() > 1) && length * 5 >= total * 4
}

/// True when a tag that comes several times is not a row, but only stands
/// around lists, like <users> with <user> inside.
fn only_wraps(nodes: &[Node], children: &[usize], name: &str, depth: usize) -> bool {
    let same = children.iter().filter(|c| nodes[**c].name == name);
    let same: Vec<usize> = same.copied().take(MAX_WRAPPERS + 1).collect();
    if same.len() > MAX_WRAPPERS || depth > MAX_DEPTH {
        return false;
    }
    let mut inside: Vec<&str> = Vec::new();
    for tag in &same {
        if nodes[*tag].has_attributes {
            return false;
        }
        for child in &nodes[*tag].children {
            let child = &nodes[*child];
            if !child.has_parts() {
                return false; // a value, so this is a row
            }
            if !inside.contains(&child.name) {
                inside.push(child.name);
            }
        }
        if inside.len() > MAX_WRAPPERS {
            return false;
        }
    }
    match inside[..] {
        [] => false,
        [child] => {
            is_plural(name, child)
                || same.iter().all(|tag| {
                    let children = &nodes[*tag].children;
                    children.is_empty() || only_wraps(nodes, children, child, depth + 1)
                })
        }
        // Not the same tags in all of them, like <data><users/></data> and
        // <data><orders/></data>
        _ => same
            .iter()
            .all(|tag| nodes[*tag].children.len() < inside.len()),
    }
}

/// True for users and user, categories and category, orderList and order.
fn is_plural(many: &str, one: &str) -> bool {
    let (many, mut one) = (many.to_lowercase(), one.to_lowercase());
    if many.len() <= one.len() {
        return false;
    }
    if one.ends_with('y') {
        one.pop();
    }
    many.contains(&one)
}

/// Counts the tags with this name, but only up to 2.
fn count(nodes: &[Node], children: &[usize], name: &str) -> usize {
    let same = children
        .iter()
        .take(1_000)
        .filter(|c| nodes[**c].name == name);
    same.take(2).count()
}

/// A list of rows inside a tag.
struct List {
    /// The tags from the first one to the row.
    path: Vec<String>,
    /// There are several rows.
    repeats: bool,
}

fn list_in(nodes: &[Node], tag: usize, depth: usize) -> Option<List> {
    let children = &nodes[tag].children;
    if depth > MAX_DEPTH {
        return None;
    }
    let named = |mut list: List| {
        list.path.insert(0, nodes[tag].name.to_string());
        list
    };
    let row = |child: usize, repeats| List {
        path: vec![nodes[child].name.to_string()],
        repeats,
    };

    let near = || children.iter().copied().take(100);
    if let Some(child) = near().find(|c| holds_next_row(nodes, *c)) {
        return Some(named(row(child, true)));
    }
    let many = near().find(|c| {
        let name = nodes[*c].name;
        nodes[*c].has_parts()
            && count(nodes, children, name) > 1
            && !only_wraps(nodes, children, name, 0)
    });
    if let Some(child) = many {
        return Some(named(row(child, true)));
    }
    if let Some(list) = near().find_map(|c| list_in(nodes, c, depth + 1)) {
        return Some(named(list));
    }
    // <orders><order><id>1</id></order></orders> is a list with one row.
    match children[..] {
        [child] if nodes[child].has_parts() => Some(named(row(child, false))),
        _ => None,
    }
}

/// True for a row that was never closed, so the next row seems to be inside it.
fn holds_next_row(nodes: &[Node], tag: usize) -> bool {
    let node = &nodes[tag];
    let mut inside = nodes[tag + 1..].iter();
    node.broken
        && inside
            .by_ref()
            .take_while(|other| other.start < node.end)
            .any(|other| other.name == node.name)
}

/// Finds where another list starts in `row`, which was never closed. `columns`
/// are the ones of the rows before it.
pub fn find_next_list(row: &str, is_column: impl Fn(&str) -> bool) -> Option<usize> {
    let nodes = outline(row);
    let mut current = *nodes[0].children.first()?;
    loop {
        let children = &nodes[current].children;
        let is_list = |child: &&usize| {
            let node = &nodes[**child];
            let many = count(&nodes, children, node.name) > 1;
            node.closed
                && !is_column(node.name)
                && node.has_parts()
                && (many || list_in(&nodes, **child, 0).is_some())
        };
        if let Some(child) = children.iter().take(100).find(is_list) {
            return Some(nodes[*child].start);
        }
        // The cut can be inside a value, which was not closed either.
        current = *children.last().filter(|child| !nodes[**child].closed)?;
    }
}

/// Finds the rows that start with the tag at the start of `text`. `parents`
/// are the open tags around it, and `is_row` knows the rows found before.
pub fn find_more_rows(
    text: &str,
    parents: &[String],
    is_row: impl Fn(&str) -> bool,
) -> Option<RowTag> {
    let mut sample: String = parents.iter().map(|name| format!("<{name}>")).collect();
    sample.push_str(text);
    let nodes = outline(&sample);
    let mut around = 0;
    for _ in parents {
        around = *nodes[around].children.first()?;
    }

    let siblings = &nodes[around].children;
    let first = *siblings.first()?;
    let name = nodes[first].name;
    let same = siblings.iter().filter(|c| nodes[**c].name == name);
    let repeats = same.clone().count() > 1
        && same.clone().any(|c| nodes[*c].has_parts())
        && !only_wraps(&nodes, siblings, name, 0);
    if repeats || holds_next_row(&nodes, first) {
        return Some(RowTag {
            parents: parents.to_vec(),
            name: name.to_string(),
            nested: is_nested(&nodes, name),
        });
    }

    // A tag that was broken can stand around rows of the list before it.
    if nodes[first].children.iter().any(|c| is_row(nodes[*c].name)) {
        return None;
    }
    let mut path = list_in(&nodes, first, 0)?.path;
    let name = path.pop()?;
    let mut all = parents.to_vec();
    all.extend(path);
    Some(RowTag {
        parents: all,
        nested: is_nested(&nodes, &name),
        name,
    })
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
        has_attributes: false,
        broken: false,
    }];
    let mut open = vec![0];

    loop {
        let start = lexer.pos();
        let Some(token) = lexer.next() else {
            lift_rows(&mut nodes, &open, 1);
            return nodes;
        };
        match token {
            Token::Open {
                name,
                attributes,
                closed,
            } => {
                let index = nodes.len();
                nodes.push(Node {
                    name,
                    start,
                    end: if closed { lexer.pos() } else { sample.len() },
                    children: Vec::new(),
                    parent: open[open.len() - 1],
                    closed,
                    has_attributes: !attributes.trim().is_empty(),
                    broken: false,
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
                    for node in &open[position + 1..] {
                        nodes[*node].broken = true;
                    }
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
        find_rows(text).map(|rows| match rows {
            Rows::Tag(tag) => join(tag),
            Rows::Lists(parents) => format!("{}.*", parents.join(".")),
        })
    }

    fn join(tag: RowTag) -> String {
        let mut names = tag.parents;
        names.push(tag.name);
        names.join(".")
    }

    #[test]
    fn finds_several_lists() {
        let users = "<users><user><id>1</id></user><user><id>2</id></user></users>";
        let orders = "<orders><order><id>1</id></order></orders>";
        for (text, expected) in [
            (format!("<shop>{users}{orders}</shop>"), "shop.*"),
            // A row that holds two lists next to its values stays a row.
            (
                format!(
                    "<shop><id>5</id><name>{}</name>{users}{orders}</shop>",
                    "x".repeat(500)
                ),
                "shop",
            ),
            // The same list twice, and different lists in tags with one name.
            (format!("<shop>{users}{users}</shop>"), "shop.*"),
            (format!("<shop><all>{users}</all><all>{orders}</all></shop>"), "shop.*"),
            // Orders that only hold their lines stay together.
            ("<shop><order><line><n>1</n></line></order><order><line><n>2</n></line></order></shop>".to_string(), "shop.order"),
        ] {
            assert_eq!(name(&text).unwrap(), expected, "{text}");
        }
    }

    #[test]
    fn finds_more_rows_later() {
        let find = |text: &str| {
            let parents = ["shop".to_string()];
            find_more_rows(text, &parents, |name| name == "user").map(join)
        };
        for (text, expected) in [
            (
                "<order><id>1</id></order> <order/></shop>",
                Some("shop.order"),
            ),
            (
                "<orders><order><id>1</id></order></orders></shop>",
                Some("shop.orders.order"),
            ),
            ("<a><b><c x='1'/><c x='2'/></b></a>", Some("shop.a.b.c")),
            // Only values.
            ("<page>1</page><page>2</page>", None),
            (
                "<info><date>1</date><by>ali</by></info></shop><info/>",
                None,
            ),
            ("<usrs><user><id>1</id></user><user><id>2</id></user>", None),
        ] {
            assert_eq!(find(text).as_deref(), expected, "{text}");
        }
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
