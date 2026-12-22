use std::io::Read;
use std::io::Write;
use std::thread;

use nsh_core::prelude::*;
use portable_pty::CommandBuilder;
use portable_pty::MasterPty;
use portable_pty::PtySize;
use portable_pty::native_pty_system;
use tokio::sync::mpsc;

/// The person's login shell in a pseudo-terminal.
#[class]
pub struct Shell {
	master: Box<dyn MasterPty + Send>,
	writer: Box<dyn Write + Send>,
	output: Option<mpsc::UnboundedReceiver<String>>,
}

#[class]
impl Shell {
	/// Starts the shell.
	pub fn new() -> Result<Self, String> {
		let pair = native_pty_system().openpty(PtySize::default()).map_err(|error| return error.to_string())?;
		let mut reader = pair.master.try_clone_reader().map_err(|error| return error.to_string())?;
		let writer = pair.master.take_writer().map_err(|error| return error.to_string())?;

		let mut command = CommandBuilder::new_default_prog();
		command.env("TERM", "xterm-256color");
		pair.slave.spawn_command(command).map_err(|error| return error.to_string())?;

		let (sender, output) = mpsc::unbounded_channel();

		thread::spawn(move || {
			let mut buffer = [0; 8192];
			let mut pending = Vec::new();

			while let Ok(length @ 1..) = reader.read(&mut buffer) {
				pending.extend_from_slice(&buffer[..length]);

				if sender.send(take_text(&mut pending)).is_err() {
					break;
				}
			}
		});

		return Ok(Self { master: pair.master, writer, output: Some(output) });
	}

	/// Waits for output, and gives all that arrived. It gives `null` when the shell ended.
	pub async fn read(this: Instance<Self>) -> Option<String> {
		let mut output = this.with_mut(|shell| return shell.output.take())?;
		let mut text = output.recv().await?;

		while let Ok(more) = output.try_recv() {
			text.push_str(&more);
		}

		this.with_mut(|shell| shell.output = Some(output));

		return Some(text);
	}

	/// Sends what the person typed to the shell.
	pub fn write(&mut self, data: String) -> Result<(), String> {
		return self.writer.write_all(data.as_bytes()).map_err(|error| return error.to_string());
	}

	/// Tells the shell the size of the terminal in cells.
	pub fn resize(&self, columns: u16, rows: u16) -> Result<(), String> {
		return self
			.master
			.resize(PtySize { rows, cols: columns, ..PtySize::default() })
			.map_err(|error| return error.to_string());
	}
}

/// Takes the text that `pending` holds, and leaves the bytes of a character that the next read completes.
fn take_text(pending: &mut Vec<u8>) -> String {
	let complete = match std::str::from_utf8(pending) {
		Err(error) if error.error_len().is_none() => error.valid_up_to(),
		_ => pending.len(),
	};
	let rest = pending.split_off(complete);
	let text = String::from_utf8_lossy(pending).into_owned();
	*pending = rest;

	return text;
}
