//! The public keys that decide which releases Tasklumen accepts. This file is the only place for
//! them.

/// First the release key and then the recovery key, each as the 64 hex digits that
/// `tasklumen-release new-key` prints, with a blank between them.
///
/// There are none yet. Until then Tasklumen accepts no release and says so, and it does not ask
/// the server for one.
pub(crate) const PUBLIC: Option<&str> = None;
