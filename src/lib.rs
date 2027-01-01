//! udgrep: search Universal Dependencies treebanks (CoNLL-U) with Grew-style requests.
//!
//! ```
//! let corpus = udgrep::Corpus::from_str("# sent_id = s1\n1\tхто\tхто\tPRON\t_\tCase=Nom\t0\troot\t_\t_\n\n").unwrap();
//! let req = udgrep::Request::parse(&corpus, "pattern { X [upos=PRON] }").unwrap();
//! assert_eq!(req.count(&corpus).unwrap(), 1);
//! ```

pub mod cli;
pub mod cluster;
pub mod corpus;
pub mod json;
pub mod matcher;
pub mod pretty;
pub mod query;
pub mod strre;

#[cfg(feature = "python")]
mod python;

pub use cluster::Clustered;
pub use corpus::{Config, Corpus};
pub use matcher::{Match, Request, RequestError};
