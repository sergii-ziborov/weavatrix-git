//! Ignore rules as a chain from the user's file down to the deepest folder.

mod rules;

use std::sync::Arc;

pub(crate) use rules::Rules;

#[derive(Debug)]
pub(crate) struct Node {
    parent: Chain,
    rules: Rules,
}

pub(crate) type Chain = Option<Arc<Node>>;

/// A chain with `rules` taking precedence over `parent`.
pub(crate) fn push(parent: &Chain, rules: Rules) -> Chain {
    if rules.is_empty() {
        return parent.clone();
    }
    Some(Arc::new(Node {
        parent: parent.clone(),
        rules,
    }))
}

pub(crate) fn ignored(chain: &Chain, path: &[u8], folder: bool, fold: bool) -> bool {
    let mut node = chain.as_deref();
    while let Some(current) = node {
        if let Some(ignored) = current.rules.decide(path, folder, fold) {
            return ignored;
        }
        node = current.parent.as_deref();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{Rules, ignored, push};

    #[test]
    fn deeper_files_and_later_lines_win() {
        let root = push(
            &None,
            Rules::parse(b"", b"*.log\n!keep.log\nbuild/\nx \\ \n"),
        );
        assert!(ignored(&root, b"a/debug.log", false, false));
        assert!(!ignored(&root, b"keep.log", false, false));
        assert!(ignored(&root, b"build", true, false));
        assert!(!ignored(&root, b"build", false, false));
        assert!(ignored(&root, b"x  ", false, false));
        let nested = push(&root, Rules::parse(b"pkg/", b"/dist\n!debug.log\n"));
        assert!(ignored(&nested, b"pkg/dist", true, false));
        assert!(!ignored(&nested, b"pkg/sub/dist", true, false));
        assert!(!ignored(&nested, b"pkg/debug.log", false, false));
    }
}
