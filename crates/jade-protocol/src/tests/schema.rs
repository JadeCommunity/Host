use crate::schema;
use std::path::Path;

/// Compares the schema that the types generate with the schema file. The
/// error names the file and the task that writes it.
fn compare(generated: &str, file: &Path) -> Result<(), String> {
	let kept = std::fs::read_to_string(file).map_err(|error| format!("could not read {}: {error}", file.display()))?;

	if kept != generated {
		return Err(format!(
			"{} differs from the schema that the types generate. Run `devenv tasks run host:schema` and commit the file.",
			file.display(),
		));
	}

	return Ok(());
}

#[test]
fn the_schema_file_is_up_to_date() {
	let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(schema::SCHEMA_PATH);

	if let Err(message) = compare(&schema::generate(), &file) {
		panic!("{message}");
	}
}

#[test]
fn a_schema_that_changed_fails_and_names_the_file() {
	let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(schema::SCHEMA_PATH);
	let changed = schema::generate().replace("\"turnEnded\"", "\"finished\"");

	let message = compare(&changed, &file).expect_err("the schema changed");

	assert!(message.contains(&file.display().to_string()), "{message}");
	assert!(message.contains("host:schema"), "{message}");
}

#[test]
fn the_schema_names_every_method_and_every_type() -> Result<(), serde_json::Error> {
	let schema: serde_json::Value = serde_json::from_str(&schema::generate())?;

	let methods = [
		"initialize",
		"subscribe",
		"unsubscribe",
		"host/status",
		"host/stop",
		"agent/list",
		"agent/refresh",
		"project/list",
		"project/add",
		"project/rename",
		"project/set_mark",
		"project/set_worktrees",
		"project/list_repositories",
		"project/remove",
		"session/list",
		"session/create",
		"session/open",
		"session/close",
		"session/prompt",
		"session/read_image",
		"session/read_worktree_output",
		"session/cancel",
		"session/cancel_started",
		"session/set_config_option",
		"session/settle",
		"session/bring_back",
		"session/delete",
		"queue/edit",
		"queue/remove",
		"queue/move",
		"queue/send_now",
		"queue/continue",
		"agent_tool/introduce",
		"agent_tool/start",
		"agent_tool/message",
		"agent_tool/list",
		"agent_tool/read",
		"agent_tool/stop",
		"permission/answer",
		"question/answer",
	];

	for method in methods {
		let description = &schema["methods"][method];

		assert!(description["params"].is_object(), "{method} has no parameters");
		assert!(description["result"].is_object(), "{method} has no result");
		assert!(description["error"].is_object(), "{method} has no error");
	}

	for name in ["Update", "SessionSnapshot", "SubscriptionUpdate", "Request", "SessionIdentifier"] {
		assert!(schema["$defs"][name].is_object(), "{name} is not in the schema");
	}

	return Ok(());
}

#[test]
fn every_type_of_the_schema_has_a_description() -> Result<(), serde_json::Error> {
	let schema: serde_json::Value = serde_json::from_str(&schema::generate())?;
	let definitions = schema["$defs"]
		.as_object()
		.map(|definitions| definitions.iter())
		.into_iter()
		.flatten();

	let missing: Vec<&String> = definitions
		.filter(|(_, definition)| {
			definition
				.get("description")
				.and_then(serde_json::Value::as_str)
				.is_none_or(str::is_empty)
		})
		.map(|(name, _)| name)
		.collect();

	assert!(missing.is_empty(), "these types have no documentation comment: {missing:?}");

	return Ok(());
}

#[test]
fn no_variant_of_a_union_has_a_member_named_like_the_tag() -> Result<(), serde_json::Error> {
	let schema: serde_json::Value = serde_json::from_str(&schema::generate())?;
	let definitions = &schema["$defs"];
	let mut clashes = Vec::new();

	let unions = definitions.as_object().into_iter().flatten().filter_map(|(name, definition)| {
		return definition["oneOf"].as_array().map(|choices| return (name, choices));
	});

	for (name, choices) in unions {
		for parts in choices.iter().filter_map(|choice| choice["allOf"].as_array()) {
			let [variant, tag] = parts.as_slice() else {
				continue;
			};

			let reference = variant["$ref"].as_str().unwrap_or_default();
			let members = &definitions[reference.trim_start_matches("#/$defs/")]["properties"];
			let tag_names = tag["properties"]
				.as_object()
				.into_iter()
				.flatten()
				.map(|(tag_name, _)| tag_name);

			clashes.extend(
				tag_names
					.filter(|tag_name| !members[tag_name.as_str()].is_null())
					.map(|tag_name| {
						return format!("{name}: {reference} has a member {tag_name}");
					}),
			);
		}
	}

	assert!(clashes.is_empty(), "{clashes:#?}");

	return Ok(());
}
