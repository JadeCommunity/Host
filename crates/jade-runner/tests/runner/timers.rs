use crate::support::Plugin;
use std::time::Duration;
use std::time::Instant;
use tokio::time::sleep;

#[tokio::test]
async fn answer_comes_after_the_timer_it_waits_for() {
	let mut plugin =
		Plugin::detecting("() => new Promise((resolve) => setTimeout((text) => resolve(text), 40, 'late'))").await;
	let start = Instant::now();

	let version = plugin.version("pi").await.expect("an answer");

	assert_eq!(version.as_deref(), Some("late"));
	assert!(start.elapsed() >= Duration::from_millis(40), "{:?}", start.elapsed());
}

#[tokio::test]
async fn timers_run_in_the_order_in_which_they_are_due() {
	let mut plugin = Plugin::detecting(
		"async () => {
			const order = [];
			const wait = (name, delay) => new Promise((resolve) => setTimeout(() => { order.push(name); resolve(); }, delay));
			await Promise.all([wait('c', 20), wait('a', 0), wait('b', 0)]);
			return order.join();
		}",
	)
	.await;

	assert_eq!(plugin.version("pi").await.expect("an answer").as_deref(), Some("a,b,c"));
}

#[tokio::test]
async fn timer_that_is_cleared_does_not_run() {
	let mut plugin = Plugin::detecting(
		"async () => {
			let runs = 0;
			clearTimeout(setTimeout(() => { runs += 100; }, 0));
			clearTimeout(undefined);
			await new Promise((resolve) => {
				const interval = setInterval(() => { if (++runs === 3) { clearInterval(interval); resolve(); } }, 1);
			});
			await new Promise((resolve) => setTimeout(resolve, 10));
			return String(runs);
		}",
	)
	.await;

	assert_eq!(plugin.version("pi").await.expect("an answer").as_deref(), Some("3"));
}

#[tokio::test]
async fn call_does_not_wait_for_a_timer_that_its_answer_does_not_need() {
	let mut plugin = Plugin::detecting("() => { setTimeout(() => {}, 60_000); return 'at once'; }").await;
	let start = Instant::now();

	let version = plugin.version("pi").await.expect("an answer");

	assert_eq!(version.as_deref(), Some("at once"));
	assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
}

#[tokio::test]
async fn what_a_call_leaves_waits_for_the_next_call() {
	let mut plugin = Plugin::detecting(
		"(() => {
			const events = [];
			return (agent) => {
				events.push(agent);
				if (agent === 'first') {
					setTimeout(() => events.push('due'), 20);
					setTimeout(() => events.push('not due'), 60_000);
				}
				return events.join();
			};
		})()",
	)
	.await;

	let first = plugin.version("first").await.expect("an answer");
	let early = plugin.version("early").await.expect("an answer");
	sleep(Duration::from_millis(40)).await;
	let late = plugin.version("late").await.expect("an answer");

	assert_eq!(first.as_deref(), Some("first"));
	assert_eq!(early.as_deref(), Some("first,early"));
	assert_eq!(late.as_deref(), Some("first,early,due,late"));
}

#[tokio::test]
async fn interval_that_came_due_several_times_runs_once() {
	let mut plugin = Plugin::detecting(
		"(() => {
			let runs = 0;
			setInterval(() => { runs += 1; }, 5);
			return () => String(runs);
		})()",
	)
	.await;

	sleep(Duration::from_millis(60)).await;
	let first = plugin.version("pi").await.expect("an answer");
	sleep(Duration::from_millis(60)).await;
	let second = plugin.version("pi").await.expect("an answer");

	assert_eq!((first.as_deref(), second.as_deref()), (Some("1"), Some("2")));
}

#[tokio::test]
async fn error_of_a_timer_goes_to_the_log_and_the_call_goes_on() {
	let mut plugin = Plugin::detecting(
		"() => new Promise((resolve) => {
			setTimeout(() => { throw new Error('in a timer'); }, 0);
			setTimeout(() => resolve('found'), 5);
		})",
	)
	.await;

	let version = plugin.version("pi").await.expect("an answer");

	assert_eq!(version.as_deref(), Some("found"));
	assert!(plugin.host().log[0].1.starts_with("Uncaught Error: in a timer\n    at "), "{:?}", plugin.host().log);
}
