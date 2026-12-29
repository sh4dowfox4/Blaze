use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::{Event, Shared};

fn persist_offline_username(shared: &Shared, username: String) {
    let saved = {
        let mut settings = shared.settings.lock().unwrap();
        if settings.offline_username == username {
            return;
        }
        settings.offline_username = username;
        settings.clone()
    };
    if let Err(e) = stl_fetch::write_json(&shared.layout.settings(), &saved) {
        shared
            .logger
            .log(&format!("failed to persist offline username: {e:#}"));
    }
    shared.emit(Event::Settings(saved));
}

/// Signs in silently with the stored refresh token or offline nickname, if any.
pub(super) async fn restore(shared: Arc<Shared>) {
    let result = shared.auth.lock().await.session().await;
    match result {
        Ok(Some(session)) => {
            let name: String = session.name().into();
            shared.set_account_name(Some(name.clone()));
            shared.emit(Event::SignedIn {
                name,
                uuid: session.uuid().into(),
            });
        }
        Ok(None) => {
            let offline_nick = shared.settings.lock().unwrap().offline_username.clone();
            if !offline_nick.trim().is_empty()
                && let Ok(player) = crate::player::Player::offline(&offline_nick)
            {
                shared.set_account_name(Some(player.name.clone()));
                shared.emit(Event::SignedInOffline {
                    name: player.name,
                    uuid: player.uuid,
                });
            } else {
                shared.set_account_name(None);
                shared.emit(Event::SignedOut);
            }
        }
        Err(e) => {
            shared.logger.log(&format!("automatic sign-in: {e:#}"));
            let offline_nick = shared.settings.lock().unwrap().offline_username.clone();
            if !offline_nick.trim().is_empty()
                && let Ok(player) = crate::player::Player::offline(&offline_nick)
            {
                shared.set_account_name(Some(player.name.clone()));
                shared.emit(Event::SignedInOffline {
                    name: player.name,
                    uuid: player.uuid,
                });
            } else {
                shared.set_account_name(None);
                shared.emit(Event::SignInFailed(format!("{e:#}")));
            }
        }
    }
}

pub(super) async fn sign_in_offline(shared: Arc<Shared>, nickname: String) {
    cancel(&shared);
    match crate::player::Player::offline(&nickname) {
        Ok(player) => {
            // Clear any stored Microsoft session so offline login always takes precedence.
            let _ = shared.auth.lock().await.sign_out().await;
            persist_offline_username(&shared, player.name.clone());
            shared.set_account_name(Some(player.name.clone()));
            shared.emit(Event::SignedInOffline {
                name: player.name,
                uuid: player.uuid,
            });
        }
        Err(e) => {
            shared.emit(Event::SignInFailed(format!("{e:#}")));
        }
    }
}

pub(super) fn sign_in(shared: Arc<Shared>) {
    let token = CancellationToken::new();
    if let Some(previous) = shared.sign_in.lock().unwrap().replace(token.clone()) {
        previous.cancel();
    }
    tokio::spawn(async move {
        let flow = async {
            let (code, poll) = {
                let auth = shared.auth.lock().await;
                let code = auth.device_code().await?;
                (code.clone(), auth.poll(code))
            };
            shared.emit(Event::SignInCode {
                code: code.user_code,
                url: code.verification_uri,
            });
            let tokens = poll.await?;
            shared.auth.lock().await.complete(tokens).await
        };
        let result = tokio::select! {
            _ = token.cancelled() => return,
            result = flow => result,
        };
        match result {
            Ok((session, warning)) => {
                persist_offline_username(&shared, String::new());
                let name: String = session.name().into();
                shared.set_account_name(Some(name.clone()));
                shared.emit(Event::SignedIn {
                    name,
                    uuid: session.uuid().into(),
                });
                if let Some(warning) = warning {
                    shared.emit(Event::Warning(warning));
                }
            }
            Err(e) => {
                shared.logger.log(&format!("sign-in: {e:#}"));
                shared.emit(Event::SignInFailed(format!("{e:#}")));
            }
        }
    });
}

pub(super) fn cancel(shared: &Shared) {
    if let Some(token) = shared.sign_in.lock().unwrap().take() {
        token.cancel();
    }
}

pub(super) async fn sign_out(shared: &Shared) {
    cancel(shared);
    persist_offline_username(shared, String::new());
    let result = shared.auth.lock().await.sign_out().await;
    shared.set_account_name(None);
    shared.emit(Event::SignedOut);
    if let Err(e) = result {
        shared.fail(e);
    }
}
