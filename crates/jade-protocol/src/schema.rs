//! The JSON Schema of the host protocol, generated from the types (D-0071).
//!
//! The repository keeps it in `crates/jade-protocol/schema`. The devenv task
//! `host:schema` writes it again, and a test fails when the file differs
//! from what the types generate.

use crate::Message;
use crate::SUBSCRIPTION_CLOSED_METHOD;
use crate::SUBSCRIPTION_UPDATE_METHOD;
use crate::SUBSCRIPTION_UPDATE_PART_METHOD;
use crate::SUPPORTED_VERSIONS;
use crate::SubscriptionClosed;
use crate::SubscriptionUpdate;
use crate::SubscriptionUpdatePart;
use crate::WorktreeCheck;
use crate::method;
use crate::method::Method;
use schemars::SchemaGenerator;
use schemars::generate::SchemaSettings;
use serde::Serialize;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

/// The path of the schema file, from the folder of the `jade-protocol` crate.
pub const SCHEMA_PATH: &str = "schema/host-protocol.schema.json";

/// Generates the JSON Schema of the protocol, as the text of the schema file.
///
/// The root schema matches any JSON-RPC message of the protocol. Under
/// `methods` it names, for each method, the schemas of its parameters, its
/// result and its errors, and whether its request changes state and so carries
/// an idempotency key. Under `notifications` it names the parameters of each
/// notification. Every type is in `$defs`.
#[must_use]
pub fn generate() -> String {
	let mut generator = SchemaSettings::draft2020_12().into_generator();
	let mut methods = Map::new();

	describe::<method::Initialize>(&mut generator, &mut methods);
	describe::<method::Subscribe>(&mut generator, &mut methods);
	describe::<method::Unsubscribe>(&mut generator, &mut methods);
	describe::<method::HostStatus>(&mut generator, &mut methods);
	describe::<method::HostStop>(&mut generator, &mut methods);
	describe::<method::AgentList>(&mut generator, &mut methods);
	describe::<method::AgentRefresh>(&mut generator, &mut methods);
	describe::<method::ProjectList>(&mut generator, &mut methods);
	describe::<method::ProjectAdd>(&mut generator, &mut methods);
	describe::<method::ProjectRename>(&mut generator, &mut methods);
	describe::<method::ProjectSetMark>(&mut generator, &mut methods);
	describe::<method::ProjectSetWorktrees>(&mut generator, &mut methods);
	describe::<method::ProjectListRepositories>(&mut generator, &mut methods);
	describe::<method::ProjectRemove>(&mut generator, &mut methods);
	describe::<method::SessionList>(&mut generator, &mut methods);
	describe::<method::SessionCreate>(&mut generator, &mut methods);
	describe::<method::SessionOpen>(&mut generator, &mut methods);
	describe::<method::SessionClose>(&mut generator, &mut methods);
	describe::<method::SessionPrompt>(&mut generator, &mut methods);
	describe::<method::SessionReadImage>(&mut generator, &mut methods);
	describe::<method::SessionReadWorktreeOutput>(&mut generator, &mut methods);
	describe::<method::SessionCancel>(&mut generator, &mut methods);
	describe::<method::SessionCancelStarted>(&mut generator, &mut methods);
	describe::<method::SessionSetConfigurationOption>(&mut generator, &mut methods);
	describe::<method::SessionSettle>(&mut generator, &mut methods);
	describe::<method::SessionBringBack>(&mut generator, &mut methods);
	describe::<method::SessionDelete>(&mut generator, &mut methods);
	describe::<method::QueueEdit>(&mut generator, &mut methods);
	describe::<method::QueueRemove>(&mut generator, &mut methods);
	describe::<method::QueueMove>(&mut generator, &mut methods);
	describe::<method::QueueSendNow>(&mut generator, &mut methods);
	describe::<method::QueueContinue>(&mut generator, &mut methods);
	describe::<method::AgentToolIntroduce>(&mut generator, &mut methods);
	describe::<method::AgentToolList>(&mut generator, &mut methods);
	describe::<method::AgentToolMessage>(&mut generator, &mut methods);
	describe::<method::AgentToolRead>(&mut generator, &mut methods);
	describe::<method::AgentToolStart>(&mut generator, &mut methods);
	describe::<method::AgentToolStop>(&mut generator, &mut methods);
	describe::<method::PermissionAnswer>(&mut generator, &mut methods);
	describe::<method::QuestionAnswer>(&mut generator, &mut methods);
	describe::<method::SettingList>(&mut generator, &mut methods);
	describe::<method::SettingSet>(&mut generator, &mut methods);
	describe::<method::PluginSwitch>(&mut generator, &mut methods);
	describe::<method::ChangesRefresh>(&mut generator, &mut methods);
	describe::<method::ChangesReadFile>(&mut generator, &mut methods);

	let notifications = json!({
		SUBSCRIPTION_UPDATE_METHOD: { "params": generator.subschema_for::<SubscriptionUpdate>() },
		SUBSCRIPTION_UPDATE_PART_METHOD: { "params": generator.subschema_for::<SubscriptionUpdatePart>() },
		SUBSCRIPTION_CLOSED_METHOD: { "params": generator.subschema_for::<SubscriptionClosed>() },
	});

	// A plugin sends it, and no method has it. The SDK of the plugins makes its types from here.
	generator.subschema_for::<WorktreeCheck>();

	let message = generator.subschema_for::<Message>();

	let root = json!({
		"$schema": "https://json-schema.org/draft/2020-12/schema",
		"title": "Jade host protocol",
		"description": "The messages that a client and the host exchange over the socket, as JSON-RPC 2.0, with the session model of D-0040. A receiver ignores members it does not know, and keeps values of open enums that it does not know (D-0071).",
		"protocolVersion": SUPPORTED_VERSIONS.maximum,
		"allOf": [message],
		"methods": methods,
		"notifications": notifications,
		"$defs": generator.take_definitions(true),
	});

	return to_text(&sorted(root));
}

/// Orders the members of every object by name. Whether `serde_json` keeps
/// members in the order they were added depends on the features that the
/// build turns on, and the file must not.
fn sorted(value: Value) -> Value {
	return match value {
		Value::Object(object) => {
			let mut members: Vec<(String, Value)> = object.into_iter().collect();
			members.sort_by(|(left, _), (right, _)| return left.cmp(right));

			Value::Object(
				members
					.into_iter()
					.map(|(name, member)| return (name, sorted(member)))
					.collect(),
			)
		}
		Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
		other => other,
	};
}

fn describe<M>(generator: &mut SchemaGenerator, methods: &mut Map<String, Value>)
where
	M: Method,
{
	let description = json!({
		"params": generator.subschema_for::<M::Parameters>(),
		"result": generator.subschema_for::<M::Result>(),
		"error": generator.subschema_for::<M::Error>(),
		"changesState": M::CHANGES_STATE,
	});

	methods.insert(M::NAME.to_owned(), description);
}

/// Writes JSON with tabs, as the repository's `.editorconfig` asks, and a
/// final line feed.
fn to_text(value: &Value) -> String {
	let mut buffer = Vec::new();
	let formatter = serde_json::ser::PrettyFormatter::with_indent(b"\t");
	let mut serializer = serde_json::Serializer::with_formatter(&mut buffer, formatter);

	// Writing a `Value` to a vector cannot fail, and it is UTF-8.
	value.serialize(&mut serializer).unwrap_or_default();
	let mut text = String::from_utf8(buffer).unwrap_or_default();
	text.push('\n');

	return text;
}
