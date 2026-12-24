use jade_client::Client;
use jade_protocol::PromptContent;
use jade_protocol::TextContent;
use jade_protocol::method::PermissionAnswer;
use jade_protocol::method::PermissionAnswerParameters;
use jade_protocol::method::ProjectAdd;
use jade_protocol::method::ProjectAddParameters;
use jade_protocol::method::QuestionAnswer;
use jade_protocol::method::QuestionAnswerParameters;
use jade_protocol::method::SessionCancel;
use jade_protocol::method::SessionCreate;
use jade_protocol::method::SessionCreateParameters;
use jade_protocol::method::SessionDelete;
use jade_protocol::method::SessionOpen;
use jade_protocol::method::SessionParameters;
use jade_protocol::method::SessionPrompt;
use jade_protocol::method::SessionPromptParameters;
use jade_protocol::method::SessionSetConfigurationOption;
use jade_protocol::method::SessionSetConfigurationOptionParameters;
use jade_protocol::method::SessionSettle;
use jade_protocol::method::SettingSet;
use jade_protocol::method::SettingSetParameters;
use rune::AppHandle;

use super::refusal::refusal;
use crate::shell::Answer;
use crate::shell::Intent;
use crate::shell::Reply;
use crate::shell::ShellState;

/// Sends the request of `intent` to the host, and gives the shell its reply.
pub async fn answer(client: Client, shell: AppHandle<ShellState>, intent: Intent) {
	let reply = match intent {
		Intent::Open(session) => {
			let result = client
				.request::<SessionOpen>(&SessionParameters { session: session.clone() })
				.await;

			Reply::Opened { session, result: result.map_err(refusal) }
		}
		Intent::Create { project, agent, model } => {
			let result = client
				.request::<SessionCreate>(&SessionCreateParameters { project: Some(project), agent, model, mode: None })
				.await;

			Reply::Created(result.map_err(refusal))
		}
		Intent::AddProject { folder } => {
			let result = client.request::<ProjectAdd>(&ProjectAddParameters { folder, name: None }).await;

			Reply::ProjectAdded(result.map_err(refusal))
		}
		Intent::Prompt { session, text } => {
			let prompt = vec![PromptContent::Text(TextContent::new(text))];
			let parameters = SessionPromptParameters { session: session.clone(), prompt };
			let result = client.request::<SessionPrompt>(&parameters).await;

			Reply::Prompted { session, result: result.map(drop).map_err(refusal) }
		}
		Intent::Cancel(session) => {
			let result = client
				.request::<SessionCancel>(&SessionParameters { session: session.clone() })
				.await;

			Reply::Cancelled { session, result: result.map_err(refusal) }
		}
		Intent::SetOption { session, option, value } => {
			let parameters = SessionSetConfigurationOptionParameters { session: session.clone(), option, value };
			let result = client.request::<SessionSetConfigurationOption>(&parameters).await;

			Reply::OptionSet { session, result: result.map_err(refusal) }
		}
		Intent::Settle(session) => {
			let result = client
				.request::<SessionSettle>(&SessionParameters { session: session.clone() })
				.await;

			Reply::Settled { session, result: result.map_err(refusal) }
		}
		Intent::Delete(session) => {
			let result = client
				.request::<SessionDelete>(&SessionParameters { session: session.clone() })
				.await;

			Reply::Deleted { session, result: result.map(|deleted| return deleted.outcome).map_err(refusal) }
		}
		Intent::Answer { session, answer } => {
			let ask = answer.key();
			let result = match answer {
				Answer::Permission { request, option } => {
					let parameters = PermissionAnswerParameters { session: session.clone(), request, option };

					client.request::<PermissionAnswer>(&parameters).await.map_err(refusal)
				}
				Answer::Question { question, answer } => {
					let parameters = QuestionAnswerParameters { session: session.clone(), question, answer };

					client.request::<QuestionAnswer>(&parameters).await.map_err(refusal)
				}
			};

			Reply::Answered { session, ask, result }
		}
		Intent::SetSetting { setting, value } => {
			let parameters = SettingSetParameters { plugin: setting.plugin.clone(), key: setting.key.clone(), value };
			let result = client.request::<SettingSet>(&parameters).await;

			Reply::SettingSet { setting, result: result.map_err(refusal) }
		}
	};

	shell.update(move |state, _| state.receive(reply));
}
