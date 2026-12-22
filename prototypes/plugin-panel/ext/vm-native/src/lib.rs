use nsh_core::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};

static CLAIMED: AtomicBool = AtomicBool::new(false);

/// What only the main application should reach.
#[module]
pub struct Bridge;

#[module]
impl Bridge {
    /// Without protection.
    pub fn open_secret() -> String { "SECRET".to_owned() }
    /// Only the first engine that asks gets it.
    pub fn claim() -> Result<String, String> {
        if CLAIMED.swap(true, Ordering::SeqCst) { return Err("already claimed".to_owned()); }
        Ok("CLAIMED SECRET".to_owned())
    }
}

#[native_module("vm-native")]
fn native(registry: &mut Registry) { registry.module::<Bridge>(); }

#[cfg(target_os = "macos")]
mod plugin {
    use nsh_core::JsonValue;
    use nsh_engine::{HostCall, HostChannel, Policy};
    use nsh_core::access::Capabilities;
    use nsh_platform_macos::{AppOptions, AppView, Bundle, ComponentContext, Limits, NativeComponent};
    use nsh_platform_macos::objc2::{MainThreadMarker, rc::Retained};
    use nsh_platform_macos::objc2_app_kit::NSView;
    use std::collections::HashMap;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    pub struct Plugin { view: Rc<AppView>, channel: HostChannel, waiting: Arc<Mutex<HashMap<u64, HostCall>>> }

    impl Plugin {
        pub fn new(context: ComponentContext) -> Self {
            let channel = HostChannel::new();
            let waiting: Arc<Mutex<HashMap<u64, HostCall>>> = Arc::default();
            let calls = waiting.clone();
            let next = Mutex::new(0u64);
            channel.handle("request", move |mut call: HostCall| {
                let mut next = next.lock().unwrap();
                *next += 1;
                let data = call.take_data();
                calls.lock().unwrap().insert(*next, call);
                context.emit("request", serde_json::json!({ "identifier": *next, "data": data }));
            });
            let limits = Limits { memory_bytes: 64 << 20, call_budget: Duration::from_millis(500), ..Limits::default() };
            let options = AppOptions { app_id: "plugin.pull-requests".into(), host: channel.clone(), limits, transparent: true, ..AppOptions::default() };
            Self { view: AppView::new(MainThreadMarker::new().unwrap(), options), channel, waiting }
        }
    }

    impl NativeComponent for Plugin {
        fn view(&self) -> Retained<NSView> { self.view.view() }
        fn set_prop(&mut self, name: &str, value: Option<&JsonValue>) {
            if name != "source" { return; }
            let Some(source) = value.and_then(JsonValue::as_str) else { return };
            let mut granted = Capabilities::default();
            granted.host = vec!["request".into()];
            let policy = Policy { harden: true, declared: Some(granted.clone()), granted: Some(granted) };
            self.view.load(Bundle::source(source.to_owned()).with_policy(policy).into());
        }
        fn command(&mut self, name: &str, args: &JsonValue) {
            match name {
                "answer" => if let Some(call) = args["identifier"].as_u64().and_then(|id| self.waiting.lock().unwrap().remove(&id)) { call.resolve(args["value"].clone()); },
                "event" => { let _ = self.channel.send("event", args.clone()); }
                _ => {}
            }
        }
    }
}

#[cfg(target_os = "macos")]
#[native_components(macos)]
fn components(components: &nsh_platform_macos::Components) {
    components.register("jade.plugin", std::rc::Rc::new(|context| Box::new(plugin::Plugin::new(context)) as Box<dyn nsh_platform_macos::NativeComponent>));
}
