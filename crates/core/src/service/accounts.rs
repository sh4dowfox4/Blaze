use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::{Event, Shared};

/// Signs in silently with the stored refresh token, if there is one.
pub(super) async fn restore(shared: Arc<Shared>) {
    let result = shared.auth.lock().await.session().await;
    match result {
        Ok(Some(session)) => shared.emit(Event::SignedIn {
            name: session.name().into(),
            uuid: session.uuid().into(),
        }),
        Ok(None) => shared.emit(Event::SignedOut),
        Err(e) => {
            shared.logger.log(&format!("automatic sign-in: {e:#}"));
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
                shared.emit(Event::SignedIn {
                    name: session.name().into(),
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
    let result = shared.auth.lock().await.sign_out().await;
    shared.emit(Event::SignedOut);
    if let Err(e) = result {
        shared.fail(e);
    }
}
