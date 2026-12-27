use super::index::Entry;
use super::index::FileIndex;
use nucleo_matcher::Config;
use nucleo_matcher::Matcher;
use nucleo_matcher::Utf32Str;
use nucleo_matcher::pattern::AtomKind;
use nucleo_matcher::pattern::CaseMatching;
use nucleo_matcher::pattern::Normalization;
use nucleo_matcher::pattern::Pattern;
use std::cmp::Reverse;
use std::collections::HashMap;

/// An index that a search goes through.
pub(super) struct SearchedIndex<'a> {
	pub index: &'a FileIndex,

	/// The files in it that the session edited, by their path, with their place in the order
	/// in which it did, the last one first.
	pub edited: HashMap<&'a str, usize>,

	/// The folders in it where the session works, as paths that end with a slash. An empty
	/// one stands for all of the index.
	pub worked_in: Vec<&'a str>,
}

/// An entry that a search found, by its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Hit {
	pub index: usize,
	pub entry: usize,
}

/// How good a hit is. The least one comes first, and the members count in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
	class: Class,
	place: Place,

	/// Whether the name alone has every part.
	in_name: Reverse<bool>,
	score: Reverse<u32>,
	name_length: usize,
	path_length: usize,
}

/// What of the query a path has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
	/// Every part, and the session edited the file.
	Edited,

	/// Every part.
	Whole,

	/// The letters of the query, apart from each other.
	Scattered,
}

/// Where an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
	/// Where the session works.
	WorkedIn,

	Elsewhere,

	/// In a worktree in which the session did nothing.
	OtherWorktree,
}

impl SearchedIndex<'_> {
	fn place_of(&self, entry: &Entry) -> Place {
		if self.worked_in.iter().any(|folder| return entry.path.starts_with(folder)) {
			return Place::WorkedIn;
		}

		if entry.is_in_worktree {
			return Place::OtherWorktree;
		}

		return Place::Elsewhere;
	}
}

/// The best `limit` entries for `query`, the best one first, and how many there are.
pub(super) fn search(indexes: &[SearchedIndex], query: &str, limit: usize) -> (Vec<Hit>, usize) {
	let parts = query.split_whitespace().count();

	if parts == 0 {
		return first_of(
			rank_all(indexes, |searched, entry| {
				let edited = searched.edited.get(&*entry.path).copied().unwrap_or(usize::MAX);
				let depth = entry.path.bytes().filter(|byte| return *byte == b'/').count();

				// What starts with a dot is seldom meant.
				return Some((edited, searched.place_of(entry), depth, entry.name().starts_with('.')));
			}),
			limit,
		);
	}

	let whole = pattern(query, AtomKind::Substring);
	// Two parts of scattered letters would fit nearly every path.
	let scattered = (parts == 1).then(|| return pattern(query, AtomKind::Fuzzy));
	let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
	let mut buffer = Vec::new();

	return first_of(
		rank_all(indexes, |searched, entry| {
			let mut score = |pattern: &Pattern, text: &str| {
				return pattern.score(Utf32Str::new(text, &mut buffer), &mut matcher);
			};

			let (class, pattern, of_path) = score(&whole, &entry.path)
				.map(|score| {
					let class = searched.edited.get(&*entry.path).map_or(Class::Whole, |_| return Class::Edited);

					return (class, &whole, score);
				})
				.or_else(|| {
					let scattered = scattered.as_ref()?;

					return score(scattered, &entry.path).map(|score| return (Class::Scattered, scattered, score));
				})?;

			let of_name = score(pattern, entry.name());

			return Some(Rank {
				class,
				place: searched.place_of(entry),
				in_name: Reverse(of_name.is_some()),
				score: Reverse(of_name.unwrap_or(of_path)),
				name_length: entry.name().len(),
				path_length: entry.path.len(),
			});
		}),
		limit,
	);
}

/// The parts of `query`. The case does not count, because the keyboard of a phone starts a
/// word with a capital.
fn pattern(query: &str, kind: AtomKind) -> Pattern {
	return Pattern::new(query, CaseMatching::Ignore, Normalization::Smart, kind);
}

/// Every entry to which `rank` gives a rank.
fn rank_all<Rank>(
	indexes: &[SearchedIndex],
	mut rank: impl FnMut(&SearchedIndex, &Entry) -> Option<Rank>,
) -> Vec<(Rank, Hit)> {
	let mut ranked = Vec::new();

	for (index, searched) in indexes.iter().enumerate() {
		for (entry, found) in searched.index.entries.iter().enumerate() {
			if let Some(rank) = rank(searched, found) {
				ranked.push((rank, Hit { index, entry }));
			}
		}
	}

	return ranked;
}

/// The first `limit` hits, in order, and how many there are.
fn first_of<Rank>(mut ranked: Vec<(Rank, Hit)>, limit: usize) -> (Vec<Hit>, usize)
where
	Rank: Ord,
{
	let total = ranked.len();

	// Only the first ones need an order.
	if total > limit {
		ranked.select_nth_unstable(limit);
		ranked.truncate(limit);
	}

	ranked.sort_unstable();

	return (ranked.into_iter().map(|(_, hit)| return hit).collect(), total);
}
