//! The Files tab without the drawing (#277): a folder's tree loaded one folder at a time with
//! `.gitignore` and git's state, which paths belong to the project, a file's text with its
//! encoding and line endings kept, what to do when the file changed on disk meanwhile, new /
//! rename / delete, and file paths found in a chat's text. Everything that touches the disk or
//! runs git blocks, so callers run it off the UI thread.

pub mod dir;
pub mod doc;
pub mod drafts;
pub mod link;
pub mod ops;
pub mod place;
pub mod state;
pub mod syntax;
pub mod text;
pub mod tree;
