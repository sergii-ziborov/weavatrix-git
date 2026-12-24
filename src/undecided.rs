/// Why the engine gives no answer for a path.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Undecided {
    Submodule,
    Filter(String),
    Ident,
    Encoding(String),
    ConfigUnknown,
    MissingObject,
    TooLarge,
    NameNotUnicode,
    Unreadable,
}
