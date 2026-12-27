//! What the host does with the arguments of git (D-0034).

/// The name of the program that this is about.
const PROGRAM: &str = "git";

/// The commands that show changes. For these a repository can name programs, in
/// `diff.external` and in the drivers of `.gitattributes`, which no variable turns
/// off.
const SHOWING_CHANGES: &[&str] = &[
	"blame",
	"diff",
	"diff-files",
	"diff-index",
	"diff-tree",
	"format-patch",
	"log",
	"range-diff",
	"show",
	"whatchanged",
];

/// Turns those programs off.
const WITHOUT_PROGRAMS: [&str; 2] = ["--no-ext-diff", "--no-textconv"];

/// Turns them on again when it comes later.
const WITH_PROGRAMS: [&str; 2] = ["--ext-diff", "--textconv"];

/// The arguments that the program `name` gets for `arguments`: the same ones, unless
/// it is git. Nothing when the host refuses one.
///
/// The command must come first. The options before it can move git to another
/// folder, as `-C` does, and change its configuration, as `-c` does.
pub(in crate::plugin) fn checked_arguments(name: &str, mut arguments: Vec<String>) -> Option<Vec<String>> {
	if name != PROGRAM {
		return Some(arguments);
	}

	let command = arguments.first().filter(|first| return !first.starts_with('-'))?;
	let shows_changes = SHOWING_CHANGES.contains(&command.as_str());

	let is_refused = arguments
		.iter()
		.take_while(|argument| return *argument != "--")
		.any(|argument| return WITH_PROGRAMS.contains(&argument.as_str()));

	if is_refused {
		return None;
	}

	if shows_changes {
		arguments.splice(1..1, WITHOUT_PROGRAMS.map(str::to_owned));
	}

	return Some(arguments);
}
