//! Error codes of JSON-RPC 2.0 and of this protocol.
//!
//! The protocol's own codes sit in the range that JSON-RPC 2.0 reserves for
//! implementations, from -32000 to -32099. The codes from -32000 to -32009
//! belong to the socket, and apply to every method. The codes from -32010 on
//! are the reasons for which a method fails, in
//! [`crate::method::reason`], and each method lists its own.

/// The frame holds text that is not JSON.
pub const PARSE_ERROR: i64 = -32700;

/// The JSON is not a valid JSON-RPC 2.0 message.
pub const INVALID_REQUEST: i64 = -32600;

/// The host has no such method.
pub const METHOD_NOT_FOUND: i64 = -32601;

/// The parameters of the method are not valid.
pub const INVALID_PARAMS: i64 = -32602;

/// The host failed while it ran the method.
pub const INTERNAL_ERROR: i64 = -32603;

/// The client and the host share no protocol version. The error's data names
/// both ranges.
pub const NO_COMMON_VERSION: i64 = -32000;

/// The client sent a request before `initialize`.
pub const NOT_INITIALIZED: i64 = -32001;

/// The client sent a binary frame, and no streams exist yet (D-0053).
pub const BINARY_FRAMES_UNSUPPORTED: i64 = -32002;

/// A request used an idempotency key that another request already used.
pub const IDEMPOTENCY_KEY_REUSED: i64 = -32003;

/// The host has no topic with that name.
pub const UNKNOWN_TOPIC: i64 = -32004;

/// The host no longer keeps the updates that the client missed. The client
/// needs a snapshot instead.
pub const RESYNCHRONIZATION_REQUIRED: i64 = -32005;

/// A message does not fit in a frame: the request of the client, or the answer
/// to it. The error's data gives its length and the longest that fits. Asking
/// again gives the same error.
pub const MESSAGE_TOO_LONG: i64 = -32006;

/// No session of the index has the identifier.
pub const SESSION_NOT_FOUND: i64 = -32010;

/// The session is not open, so no agent runs it.
pub const SESSION_NOT_OPEN: i64 = -32011;

/// A turn is running in the session. Only a host without a queue answers so.
pub const TURN_RUNNING: i64 = -32012;

/// No project has the identifier.
pub const PROJECT_NOT_FOUND: i64 = -32013;

/// The folder of the project no longer exists.
pub const PROJECT_FOLDER_MISSING: i64 = -32014;

/// The path does not name a folder on the host.
pub const FOLDER_NOT_FOUND: i64 = -32015;

/// A name was empty.
pub const NAME_EMPTY: i64 = -32016;

/// No plugin declares an agent with the identifier.
pub const AGENT_NOT_FOUND: i64 = -32017;

/// The agent cannot start a session in its state.
pub const AGENT_NOT_READY: i64 = -32018;

/// The session has no configuration option with the identifier.
pub const CONFIGURATION_OPTION_NOT_FOUND: i64 = -32019;

/// The value does not fit the configuration option.
pub const CONFIGURATION_OPTION_VALUE_INVALID: i64 = -32020;

/// The session has no permission request with the identifier.
pub const PERMISSION_REQUEST_NOT_FOUND: i64 = -32021;

/// The permission request no longer waits for an answer.
pub const PERMISSION_REQUEST_NOT_PENDING: i64 = -32022;

/// The permission request has no option with the identifier.
pub const PERMISSION_OPTION_NOT_FOUND: i64 = -32023;

/// The session has no question with the identifier.
pub const QUESTION_NOT_FOUND: i64 = -32024;

/// The question no longer waits for an answer.
pub const QUESTION_NOT_PENDING: i64 = -32025;

/// The answer does not fit the question.
pub const ANSWER_INVALID: i64 = -32026;

/// No loaded plugin has the identifier.
pub const PLUGIN_NOT_FOUND: i64 = -32027;

/// The plugin has no setting with the key.
pub const SETTING_NOT_FOUND: i64 = -32028;

/// The configuration file sets the setting, so a client cannot change it.
pub const SETTING_SET_IN_FILE: i64 = -32029;

/// The value does not fit the setting.
pub const SETTING_VALUE_INVALID: i64 = -32030;

/// The agent does not offer the model, or the model does not have the effort.
pub const MODEL_NOT_OFFERED: i64 = -32031;

/// The agent does not offer the permission mode.
pub const MODE_NOT_OFFERED: i64 = -32032;

/// Sessions have work that ends with the host, so the host goes on.
pub const SESSIONS_WORKING: i64 = -32033;

/// The host stops, so it starts no turn and no agent.
pub const HOST_STOPPING: i64 = -32034;

/// The model of the session takes no images.
pub const IMAGES_NOT_TAKEN: i64 = -32035;

/// The model of the session takes images, and none of this media type.
pub const IMAGE_TYPE_NOT_TAKEN: i64 = -32036;

/// An image of a prompt has more bytes than the host takes.
pub const IMAGE_TOO_LARGE: i64 = -32037;

/// The bytes of an image are not an image of its media type.
pub const IMAGE_INVALID: i64 = -32038;

/// The blocks of a prompt are too long together.
pub const PROMPT_TOO_LARGE: i64 = -32039;

/// The session has no image with the identifier.
pub const IMAGE_NOT_FOUND: i64 = -32040;

/// The queue of the session does not have the prompt.
pub const QUEUED_PROMPT_NOT_FOUND: i64 = -32041;

/// The queue of the session has as many prompts as it takes.
pub const QUEUE_FULL: i64 = -32042;

/// No agent that runs has the secret.
pub const CALLER_NOT_FOUND: i64 = -32043;

/// Too many sessions under the one of a person have not finished.
pub const UNFINISHED_LIMIT_REACHED: i64 = -32044;

/// As many started sessions work as the host lets.
pub const STARTED_LIMIT_REACHED: i64 = -32045;

/// The agent of a new session did not start.
pub const SESSION_START_FAILED: i64 = -32046;

/// The caller started no session with the identifier.
pub const SESSION_NOT_STARTED_BY_CALLER: i64 = -32047;

/// No session started the one of the caller, or it is settled.
pub const PARENT_UNAVAILABLE: i64 = -32048;

/// The turn of the caller was stopped.
pub const TURN_STOPPED: i64 = -32049;

/// The name of an icon or of a color is not written as one.
pub const MARK_NAME_INVALID: i64 = -32050;

/// The session does not run with the effort that was picked with its model.
pub const EFFORT_NOT_SET: i64 = -32051;

/// No plugin that is on has the view.
pub const VIEW_NOT_FOUND: i64 = -32052;

/// The plugin of a view did not give what a client asked for.
pub const VIEW_FAILED: i64 = -32053;

/// A command of a project is one that no shell can get.
pub const COMMAND_INVALID: i64 = -32055;

/// A new session cannot have a worktree that a client chose.
pub const WORKTREE_NOT_POSSIBLE: i64 = -32056;

/// The session has no worktree in the folder.
pub const WORKTREE_NOT_FOUND: i64 = -32057;

/// A prompt mentions a path outside of what its session can reach.
pub const MENTION_OUTSIDE: i64 = -32058;

/// The text of a prompt does not have a mention where the prompt says.
pub const MENTION_INVALID: i64 = -32059;
