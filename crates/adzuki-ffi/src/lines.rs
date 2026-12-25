//! `adzuki_edit::lines` for the app: an edit named by the text it changes, made on any version of a file.

/// See [`adzuki_edit::LineEdit`].
#[derive(Clone, Debug, uniffi::Enum)]
pub enum LineEdit {
    Insert {
        entry: String,
        date: String,
    },
    Remove {
        old: String,
        at: Option<u32>,
    },
    Replace {
        old: String,
        new: String,
        at: Option<u32>,
    },
    RemoveLine {
        line: String,
    },
    Mark {
        header: String,
        at: Option<u32>,
        add: String,
    },
    Include {
        line: String,
    },
    Balance {
        line: String,
        date: String,
        account: String,
        replacing: Option<String>,
    },
    RenameAccount {
        from: String,
        to: String,
    },
    RenamePayee {
        from: String,
        to: String,
    },
}

impl From<LineEdit> for adzuki_edit::LineEdit {
    fn from(e: LineEdit) -> Self {
        match e {
            LineEdit::Insert { entry, date } => Self::Insert { entry, date },
            LineEdit::Remove { old, at } => Self::Remove { old, at },
            LineEdit::Replace { old, new, at } => Self::Replace { old, new, at },
            LineEdit::RemoveLine { line } => Self::RemoveLine { line },
            LineEdit::Mark { header, at, add } => Self::Mark { header, at, add },
            LineEdit::Include { line } => Self::Include { line },
            LineEdit::Balance {
                line,
                date,
                account,
                replacing,
            } => Self::Balance {
                line,
                date,
                account,
                replacing,
            },
            LineEdit::RenameAccount { from, to } => Self::RenameAccount { from, to },
            LineEdit::RenamePayee { from, to } => Self::RenamePayee { from, to },
        }
    }
}

/// `text` with `edit` made; nil when what it changes isn't there as it was, or can't be told from another copy.
#[uniffi::export]
pub fn edit_lines(text: &str, edit: LineEdit) -> Option<String> {
    adzuki_edit::edit_lines(text, &edit.into())
}

/// How often an account, or one under it, is named in `text`.
#[uniffi::export]
pub fn count_account(text: &str, name: &str) -> u32 {
    adzuki_edit::lines::count_account(text, name) as u32
}

/// How many transactions and `payee:` lines of `text` name a payee.
#[uniffi::export]
pub fn count_payee(text: &str, name: &str) -> u32 {
    adzuki_edit::lines::count_payee(text, name) as u32
}
