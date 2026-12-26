use crate::SessionIdentifier;
use crate::Topic;

#[test]
fn topic_names_read_back_as_the_same_topic() {
	let topics = [
		Topic::Session(SessionIdentifier::new("01JADE")),
		Topic::Started(SessionIdentifier::new("01JADE")),
		Topic::Index,
		Topic::Agents,
		Topic::Projects,
		Topic::Settings,
	];

	let names = ["session/01JADE", "started/01JADE", "index", "agents", "projects", "settings"];

	for (topic, name) in topics.into_iter().zip(names) {
		assert_eq!(topic.to_string(), name);
		assert_eq!(name.parse::<Topic>(), Ok(topic));
	}
}

#[test]
fn a_name_that_is_not_a_topic_is_refused() {
	for name in ["session/", "started/", "sessions", "", "index/1"] {
		let error = name.parse::<Topic>().expect_err(name);

		assert_eq!(error.name, name);
	}
}
