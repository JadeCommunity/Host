use std::time::{Duration, Instant};
use wasmtime::component::{Component, HasSelf, Linker, ResourceTable, bindgen};
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

bindgen!({ path: "../wit", world: "runner", imports: { default: async }, exports: { default: async } });

struct State { wasi: WasiCtx, table: ResourceTable, limits: StoreLimits }
impl WasiView for State { fn ctx(&mut self) -> WasiCtxView<'_> { WasiCtxView { ctx: &mut self.wasi, table: &mut self.table } } }
impl jade::runner::host::Host for State {
	async fn call(&mut self, name: String, payload: String) -> Result<String, String> {
		if name != "programs.run" || payload != "gh" { return Err(format!("{payload} is not allowed")); }
		tokio::time::sleep(Duration::from_millis(20)).await;
		Ok(r#"[{"title":"One","url":"u"}]"#.to_owned())
	}
}
type Failure = Box<dyn std::error::Error + Send + Sync>;

async fn start(engine: &Engine, linker: &Linker<State>, component: &Component, source: &str) -> Result<(Store<State>, Runner), Failure> {
	let mut store = Store::new(engine, State { wasi: WasiCtx::builder().build(), table: ResourceTable::new(), limits: StoreLimitsBuilder::new().memory_size(64 << 20).build() });
	store.limiter(|state| &mut state.limits);
	store.set_epoch_deadline(1);
	store.epoch_deadline_async_yield_and_update(1);
	let runner = Runner::instantiate_async(&mut store, component, linker).await?;
	runner.call_load(&mut store, source).await??;
	Ok((store, runner))
}

#[tokio::main]
async fn main() -> Result<(), Failure> {
	let arguments: Vec<String> = std::env::args().collect();
	let source = std::fs::read_to_string(&arguments[2])?;
	let mut config = Config::new();
	config.wasm_component_model(true).epoch_interruption(true);
	let engine = Engine::new(&config)?;
	let ticker = engine.clone();
	std::thread::spawn(move || loop { std::thread::sleep(Duration::from_millis(10)); ticker.increment_epoch(); });
	let began = Instant::now();
	let component = Component::from_file(&engine, &arguments[1])?;
	println!("compile the runner once: {:?}", began.elapsed());
	let mut linker = Linker::new(&engine);
	wasmtime_wasi::p2::add_to_linker_async(&mut linker)?;
	jade::runner::host::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)?;

	for _ in 0..3 { let began = Instant::now(); let _ = start(&engine, &linker, &component, &source).await?; println!("start a plugin: {:?}", began.elapsed()); }
	let (mut store, runner) = start(&engine, &linker, &component, &source).await?;
	for name in ["list", "denied", "sleep", "count", "count"] {
		let began = Instant::now();
		println!("{name}: {:?} in {:?}", runner.call_handle(&mut store, name, "").await?, began.elapsed());
	}
	let mut times = Vec::new();
	let mut bytes = 0;
	for path in &arguments[3..] { for line in std::fs::read_to_string(path)?.lines() {
		let began = Instant::now();
		runner.call_handle(&mut store, "line", line).await??;
		times.push((began.elapsed(), line.len())); bytes += line.len();
	} }
	times.sort();
	let total: Duration = times.iter().map(|time| time.0).sum();
	println!("lines: {} ({} KB), median {:?}, p99 {:?}, worst {:?}, total {total:?}", times.len(), bytes / 1024, times[times.len() / 2].0, times[times.len() * 99 / 100].0, times[times.len() - 1]);
	for size in [100_000, 1_000_000] {
		let line = format!(r#"{{"type":"x","text":"{}"}}"#, "a".repeat(size));
		let began = Instant::now(); let answer = runner.call_handle(&mut store, "line", &line).await; println!("line of {size} bytes: ok {} in {:?}", matches!(answer, Ok(Ok(_))), began.elapsed());
	}
	let began = Instant::now();
	let (other, beside) = tokio::join!(tokio::time::timeout(Duration::from_millis(500), runner.call_handle(&mut store, "loop", "")), async {
		let (mut store, runner) = start(&engine, &linker, &component, &source).await?; let answer = runner.call_handle(&mut store, "count", "").await?; Ok::<_, Failure>((answer, began.elapsed())) });
	println!("loop stopped: {} after {:?}; another plugin meanwhile: {:?}", other.is_err(), began.elapsed(), beside?);
	drop(store);
	let (mut store, runner) = start(&engine, &linker, &component, &source).await?;
	let began = Instant::now();
	println!("memory: {} in {:?}", match runner.call_handle(&mut store, "memory", "").await { Ok(answer) => format!("{answer:?}"), Err(error) => format!("trap {error}") }, began.elapsed());
	let (mut store, runner) = start(&engine, &linker, &component, &source).await?;
	println!("new instance: {:?}", runner.call_handle(&mut store, "count", "").await?);
	Ok(())
}
