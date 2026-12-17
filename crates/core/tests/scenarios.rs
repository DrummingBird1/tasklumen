//! Whole situations, played second by second through all rules.
//!
//! Each one prints what a user would read. To read them one after the other:
//!
//! ```text
//! cargo test -p tasklumen-core --test scenarios -- --nocapture --test-threads 1
//! ```

mod scenarios {
    mod below;
    mod causes;
    mod combined;
    mod devices;
    mod english;
    mod growth;
    mod limits;
    mod pc;
    mod quiet;
    mod reading;
    mod states;
    mod story;
    mod windows;
}
