//! The projects of a profile (D-0045): folders that a person added, which
//! every session belongs to.
//!
//! [`Projects`] keeps them in the profile's session database (T-0011) and
//! serves the topic `projects`, and [`add_project_methods`] serves the
//! methods on the socket. It also tells the sessions where a project's folder
//! is, through [`ProjectFolders`](crate::agent::ProjectFolders).

pub use self::methods::add_project_methods;
pub use self::projects::Projects;

mod methods;
mod projects;

#[cfg(test)]
mod tests;
