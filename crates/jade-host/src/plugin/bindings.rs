//! Bindings generated from `wit/host.wit`, for the `driver-entry` world, which
//! holds every interface of the `server-entry` world and the driver.
//!
//! The host implements the imported `programs` interface and calls the
//! exported `agents` and `driver` interfaces. A component built for
//! `server-entry` has no driver, so the host finds each export on its own
//! instead of through the world. All of them are async, so a plugin that waits
//! in a function of the host holds no thread (D-0087).

wasmtime::component::bindgen!({
	path: "../../wit",
	world: "driver-entry",
	imports: { default: async },
	exports: { default: async },
});

/// What a plugin has that starts programs beside itself. A component without it has
/// no such export, so it is no part of the world above.
pub mod background {
	wasmtime::component::bindgen!({
		path: "../../wit",
		world: "program-entry",
		imports: { default: async },
		exports: { default: async },
	});
}

/// What a plugin with a view of changes has, for the same reason.
pub mod changes {
	wasmtime::component::bindgen!({
		path: "../../wit",
		world: "changes-entry",
		imports: { default: async },
		exports: { default: async },
	});
}

/// What a plugin that knows repositories has, for the same reason.
pub mod worktrees {
	wasmtime::component::bindgen!({
		path: "../../wit",
		world: "worktrees-entry",
		imports: { default: async },
		exports: { default: async },
	});
}

/// What the runner of the plugins in JavaScript has besides those interfaces.
pub mod runner {
	wasmtime::component::bindgen!({
		path: ["../../wit", "../jade-runner/wit"],
		world: "jade:runner/runner-entry",
		imports: { default: async },
		exports: { default: async },
	});
}
