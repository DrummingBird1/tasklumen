//! Situations with a known answer: what slows the PC down, and what only looks as if it did.
//!
//! The sentence that the rules have to find is part of each scenario.

mod combined;
mod findings;
mod quiet;

use super::Scenario;

/// Every scenario. Each has a name of its own.
///
/// For every sentence that the rules can say there is at least one that ends with it. The quiet
/// ones are normal situations in which nothing may be reported.
pub fn scenarios() -> Vec<Scenario> {
    let mut all = findings::memory();
    all.extend(findings::processor());
    all.extend(findings::disks());
    all.extend(findings::slowed_down());
    all.extend(findings::update());
    all.extend(findings::antivirus());
    all.extend(findings::growth());
    all.extend(findings::graphics());
    all.extend(findings::startup());
    all.extend(findings::space());
    all.extend(findings::network());
    all.extend(findings::windows());
    all.extend(quiet::scenarios());
    all.extend(combined::scenarios());
    all
}

#[cfg(test)]
pub(super) mod tests;
