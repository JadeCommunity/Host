use super::error::ManifestError;
use jade_protocol::ViewKind;
use serde::Deserialize;

/// A view that a plugin declares in its manifest (D-0175).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewDeclaration {
	/// What the view shows. The code of the plugin has to answer for it.
	pub kind: DeclaredViewKind,

	/// Name shown to the person.
	pub name: String,

	/// Icon of the view, as a path inside the plugin's folder.
	pub icon: Option<String>,
}

/// The kinds of views that the host knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeclaredViewKind {
	/// What changed where a session works. The plugin exports `change-events`.
	Changes,
}

impl From<DeclaredViewKind> for ViewKind {
	fn from(kind: DeclaredViewKind) -> Self {
		return match kind {
			DeclaredViewKind::Changes => Self::Changes,
		};
	}
}

impl ViewDeclaration {
	pub(super) fn validate(&self, index: usize) -> Result<(), ManifestError> {
		if self.name.trim().is_empty() {
			return Err(ManifestError::invalid(format!("views[{index}].name"), "the value cannot be empty"));
		}

		return Ok(());
	}
}
