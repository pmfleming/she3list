//! What the daemon does for each method and each stream: from the message to the work, and
//! back.
//!
//! A parameter that breaks a rule is refused here, before anything is done.
use std::sync::Arc;

use bt_api::{
    MOST_KEY_BYTES, MOST_NAME_BYTES,
    audio::{DefaultSet, ProfileSet, Sound},
    bluetooth::{
        AdapterUpdated, After, AudioChanged, Changed, FileProgress, Files, Handler, OperateDevice,
        OperationProgress, PairingPrompts, ScanProgress, Scans, SendFile, StartScan,
    },
    model::Bluetooth,
    params::{
        self, AdapterOperation, AdapterOperationParams, AdapterUpdate, DeviceOperation,
        DeviceOperationParams, DevicePolicyUpdate, FileAnswer, ManagementChange, PairingAnswer,
        RequestParams, SetDefault, SetPowered, SetProfile, StopScan,
    },
    refusals::{NoRequest, NoScan, NoSound, NotBegun, NotOpened, NotSent, Trouble},
    requests::{File, FileService, Operation, Requests, Scan, ScansStopped},
};
use shelllist_daemon_core::{
    field_name,
    socket::{Answer, FieldName, Never, NotDone, Refused, Rule, Unknown},
};
use shelllist_daemon_tokio::frames::{Asker, States, refusal};

use super::{BluetoothDaemon, audio};

pub(in crate::daemon) mod adapter;

fn invalid<E>(field: FieldName, rule: Rule) -> Refused<E> {
    Refused::Invalid { field, rule }
}

fn filled<E>(field: FieldName, text: &str) -> Answer<(), E> {
    if text.is_empty() {
        return Err(invalid(field, Rule::Empty));
    }
    Ok(())
}

/// What is kept of a caller comes back in every state, and has to fit there.
fn short<E>(field: FieldName, text: &str, least: u32, most: usize) -> Answer<(), E> {
    if text.len() > most {
        let most = u32::try_from(most).unwrap_or(u32::MAX);
        return Err(invalid(field, Rule::Length { least, most }));
    }
    Ok(())
}

fn key<E>(field: FieldName, text: &str) -> Answer<(), E> {
    filled(field.clone(), text)?;
    short(field, text, 1, MOST_KEY_BYTES)
}

fn name<E>(field: FieldName, text: &str) -> Answer<(), E> {
    filled(field.clone(), text)?;
    short(field.clone(), text, 1, MOST_NAME_BYTES)?;
    // BlueZ would get only what is before it.
    if text.contains('\0') {
        return Err(invalid(field, Rule::Form));
    }
    Ok(())
}

fn adapter_operation_is_valid<E>(operation: &AdapterOperation) -> Answer<(), E> {
    match operation {
        AdapterOperation::SetAlias(alias) => name(field_name!("operation.alias"), alias),
        _ => Ok(()),
    }
}

fn device_operation_is_valid<E>(operation: &DeviceOperation) -> Answer<(), E> {
    let (field, key) = match operation {
        DeviceOperation::SetAlias(alias) => {
            return name(field_name!("operation.alias"), alias);
        }
        DeviceOperation::Pair {
            fast_pair_anti_spoofing_public_key: key,
            ..
        } => (
            field_name!("operation.fast_pair_anti_spoofing_public_key"),
            key,
        ),
        DeviceOperation::ProvisionFastPair {
            anti_spoofing_public_key: key,
        } => (field_name!("operation.anti_spoofing_public_key"), key),
        _ => return Ok(()),
    };
    match key {
        Some(key) if !crate::fast_pair::is_public_key(key) => Err(invalid(field, Rule::Form)),
        _ => Ok(()),
    }
}

/// The caller, as what it begins is kept under its name.
fn owner(asker: &Asker) -> &str {
    asker.caller().id()
}

/// The program of the caller, whose connections share their places.
fn program(asker: &Asker) -> String {
    let caller = asker.caller();
    let process = caller.process().map(|it| format!("process {it}"));
    process.unwrap_or_else(|| caller.id().to_owned())
}

impl BluetoothDaemon {
    /// Does a change, or as much of it as is done when the daemon stops.
    async fn change<T, E>(&self, work: impl Future<Output = Answer<T, E>>) -> Answer<T, E> {
        let done = self.stopping.unless(work).await;
        done.unwrap_or(Err(Refused::Unknown(Unknown::Unconfirmed)))
    }
}

impl Handler for BluetoothDaemon {
    type Caller = Asker;

    async fn snapshot(&self, (): (), _: Asker) -> Answer<Bluetooth, Never> {
        Ok(self.bluetooth.borrow().clone())
    }

    async fn set_powered(&self, params: SetPowered, _: Asker) -> Answer<After, Trouble> {
        let adapter = params.adapter_key.as_deref();
        adapter.map_or(Ok(()), |it| key(field_name!("adapter_key"), it))?;
        let changed = self.backend.set_powered(adapter, params.powered);
        self.change(async { changed.await.map_err(refusal) }).await
    }

    async fn start_scan(&self, params: params::StartScan, asker: Asker) -> Answer<Scan, NoScan> {
        let adapter = params.adapter_key.as_deref();
        adapter.map_or(Ok(()), |it| key(field_name!("adapter_key"), it))?;
        let program = program(&asker);
        let scan = self.scans.start(params, owner(&asker), &program);
        let scan = self.change(scan).await?;
        asker.follow::<StartScan>(&scan.request_id);
        Ok(scan)
    }

    async fn stop_scan(&self, params: StopScan, asker: Asker) -> Answer<ScansStopped, NoRequest> {
        let stopped = self.scans.stop(params.request_id.as_deref(), owner(&asker));
        self.change(stopped).await
    }

    async fn adapter_operation(
        &self,
        params: AdapterOperationParams,
        _: Asker,
    ) -> Answer<After, Trouble> {
        key(field_name!("key"), &params.key)?;
        adapter_operation_is_valid(&params.operation)?;
        adapter::single(Arc::clone(&self.backend), &self.stopping, params).await
    }

    async fn adapter_update(
        &self,
        params: AdapterUpdate,
        _: Asker,
    ) -> Answer<AdapterUpdated, Never> {
        key(field_name!("key"), &params.key)?;
        if params.changes == params::AdapterChanges::default() {
            return Err(invalid(field_name!("changes"), Rule::Empty));
        }
        let alias = params.changes.alias.as_deref();
        alias.map_or(Ok(()), |it| name(field_name!("changes.alias"), it))?;
        adapter::update(Arc::clone(&self.backend), &self.stopping, params).await
    }

    async fn management_update(
        &self,
        change: ManagementChange,
        _: Asker,
    ) -> Answer<After, Trouble> {
        if let Some(adapter) = &change.preferred_adapter_key {
            short(
                field_name!("preferred_adapter_key"),
                adapter,
                0,
                MOST_KEY_BYTES,
            )?;
        }
        let changed = self.backend.update_management(&change);
        self.change(async { changed.await.map_err(refusal) }).await
    }

    async fn device_policy_update(
        &self,
        params: DevicePolicyUpdate,
        _: Asker,
    ) -> Answer<After, Trouble> {
        key(field_name!("key"), &params.key)?;
        if let Some(Some(profile)) = &params.changes.preferred_audio_profile_key {
            key(field_name!("changes.preferred_audio_profile_key"), profile)?;
        }
        let changed = self
            .backend
            .update_device_policy(&params.key, &params.changes);
        self.change(async { changed.await.map_err(refusal) }).await
    }

    async fn device_operation(
        &self,
        params: DeviceOperationParams,
        asker: Asker,
    ) -> Answer<Operation, NotBegun> {
        key(field_name!("key"), &params.key)?;
        device_operation_is_valid(&params.operation)?;
        let begun = self
            .operations
            .start(params, owner(&asker), &program(&asker))?;
        asker.follow::<OperateDevice>(&begun.request_id);
        Ok(begun)
    }

    async fn operation_status(
        &self,
        params: RequestParams,
        asker: Asker,
    ) -> Answer<Operation, NoRequest> {
        let steps = self.operations.follow(&params.request_id, owner(&asker))?;
        Ok(steps.borrow().clone())
    }

    async fn cancel_operation(
        &self,
        params: RequestParams,
        asker: Asker,
    ) -> Answer<Operation, NoRequest> {
        let ended = self.operations.cancel(&params.request_id, owner(&asker));
        self.change(ended).await
    }

    async fn pairing_respond(&self, answer: PairingAnswer, _: Asker) -> Answer<(), NoRequest> {
        self.pairing.respond(&answer)
    }

    async fn open_keyring(&self, (): (), _: Asker) -> Answer<(), NotOpened> {
        // It ends the wait itself when the daemon stops: there may be a window to take away.
        self.keyring.open(&self.stopping).await
    }

    async fn file_service(&self, (): (), _: Asker) -> Answer<FileService, Never> {
        let service = self.stopping.unless(self.obex.service()).await;
        service.ok_or(Refused::NotDone(NotDone::Stopping))
    }

    async fn send_file(&self, params: params::SendFile, asker: Asker) -> Answer<File, NotSent> {
        key(field_name!("device_key"), &params.device_key)?;
        filled(field_name!("path"), &params.path)?;
        let program = program(&asker);
        let sent = self.obex.outgoing.start(params, owner(&asker), &program);
        let sent = self.change(sent).await?;
        asker.follow::<SendFile>(&sent.request_id);
        Ok(sent)
    }

    async fn cancel_file(&self, params: RequestParams, asker: Asker) -> Answer<(), NoRequest> {
        self.obex.cancel(&params.request_id, owner(&asker)).await
    }

    async fn answer_file(&self, answer: FileAnswer, _: Asker) -> Answer<(), NoRequest> {
        self.obex.answer(&answer)
    }

    async fn audio_snapshot(&self, (): (), _: Asker) -> Answer<Sound, Never> {
        Ok(self.sound.borrow().clone())
    }

    async fn audio_set_profile(&self, params: SetProfile, _: Asker) -> Answer<ProfileSet, NoSound> {
        let SetProfile {
            device_key,
            profile_key,
            remember,
        } = params;
        key(field_name!("device_key"), &device_key)?;
        key(field_name!("profile_key"), &profile_key)?;
        let remember = remember.then(|| {
            let backend = Arc::clone(&self.backend);
            let (device, profile) = (device_key.clone(), profile_key.clone());
            move || backend.remember_audio_profile(&device, &profile)
        });
        let set = audio::set_profile(&self.pairing, &device_key, &profile_key, remember);
        self.change(set).await
    }

    async fn audio_set_default(&self, params: SetDefault, _: Asker) -> Answer<DefaultSet, NoSound> {
        key(field_name!("device_key"), &params.device_key)?;
        key(field_name!("endpoint_key"), &params.endpoint_key)?;
        let set = audio::set_default(&self.pairing, &params.device_key, &params.endpoint_key);
        self.change(set).await
    }

    async fn requests(&self, (): (), asker: Asker) -> Answer<Requests, Never> {
        Ok(Requests {
            operations: self.operations.of(owner(&asker)),
            scans: self.scans.list(),
            pairing: self.pairing.prompts(),
            files: self.obex.list(),
        })
    }

    async fn changed(&self, (): (), _: Asker) -> Answer<States<Changed>, Never> {
        States::of(self.bluetooth.subscribe())
    }

    async fn audio_changed(&self, (): (), _: Asker) -> Answer<States<AudioChanged>, Never> {
        States::of(self.sound.subscribe())
    }

    async fn pairing_prompts(&self, (): (), _: Asker) -> Answer<States<PairingPrompts>, Never> {
        States::of(self.pairing.watch())
    }

    async fn scans(&self, (): (), _: Asker) -> Answer<States<Scans>, Never> {
        States::of(self.scans.watch())
    }

    async fn files(&self, (): (), _: Asker) -> Answer<States<Files>, Never> {
        States::of(self.obex.watch())
    }

    async fn operation_progress(
        &self,
        request_id: String,
        asker: Asker,
    ) -> Answer<States<OperationProgress>, NoRequest> {
        States::of(self.operations.follow(&request_id, owner(&asker))?)
    }

    async fn scan_progress(
        &self,
        request_id: String,
        asker: Asker,
    ) -> Answer<States<ScanProgress>, NoRequest> {
        States::of(self.scans.follow(&request_id, owner(&asker))?)
    }

    async fn file_progress(
        &self,
        request_id: String,
        asker: Asker,
    ) -> Answer<States<FileProgress>, NoRequest> {
        States::of(self.obex.outgoing.follow(&request_id, owner(&asker))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_breaks_a_rule_is_refused_by_the_name_of_its_field() {
        let wrong = |field, rule| Err::<(), _>(Refused::<Never>::Invalid { field, rule });
        let alias = field_name!("operation.alias");
        assert_eq!(
            adapter_operation_is_valid(&AdapterOperation::SetAlias(String::new())),
            wrong(alias.clone(), Rule::Empty)
        );
        assert_eq!(
            device_operation_is_valid(&DeviceOperation::SetAlias(String::new())),
            wrong(alias, Rule::Empty)
        );
        // The base point of the curve, in both ways to write it.
        let point = "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296\
                     4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5";
        for (key, right) in [
            (point.to_owned(), true),
            (format!("04{point}"), true),
            (format!("02{point}"), false),
            (point.replace('6', "7"), false),
            (point[2..].to_owned(), false),
            ("no key".to_owned(), false),
            (String::new(), false),
        ] {
            let pair = DeviceOperation::Pair {
                power_on: None,
                trust_after_pair: None,
                fast_pair_anti_spoofing_public_key: Some(key.clone()),
            };
            let field = field_name!("operation.fast_pair_anti_spoofing_public_key");
            let expected = if right {
                Ok(())
            } else {
                wrong(field, Rule::Form)
            };
            assert_eq!(device_operation_is_valid(&pair), expected);
            let provision = DeviceOperation::ProvisionFastPair {
                anti_spoofing_public_key: Some(key),
            };
            let field = field_name!("operation.anti_spoofing_public_key");
            let expected = if right {
                Ok(())
            } else {
                wrong(field, Rule::Form)
            };
            assert_eq!(device_operation_is_valid(&provision), expected);
        }
        assert_eq!(
            device_operation_is_valid::<Never>(&DeviceOperation::PAIR),
            Ok(())
        );
    }
}
