// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Optional embedding-host folder chooser, projected into existing Library settings.

use crate::router::Ctx;
use crate::{ActionStatus, App};
use std::sync::{Arc, Mutex};
use zaparoo_app::device_setup::Folder;
use zaparoo_app::folder_picker::{Model as Rules, State};

type Request = Arc<dyn Fn() -> bool + Send + Sync>;
type Remove = Arc<dyn Fn(u32) -> bool + Send + Sync>;

#[derive(Default)]
struct Data {
    request: Option<Request>,
    /// Gives one folder back, by the host's own number for it.
    remove: Option<Remove>,
    /// `None` until the host has said what it holds.
    folders: Option<Vec<Folder>>,
    /// The host's own last state, which it repeats on every resume;
    /// `rules` also holds what happened here since.
    #[cfg(any(feature = "hosted", all(test, feature = "mister")))]
    reported: Option<(State, u32)>,
    rules: Rules,
}

/// What a host's status says has just happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(any(feature = "hosted", all(test, feature = "mister")))]
pub enum Reported {
    NewFolder,
    /// The picker closed without one.
    NoFolder,
    /// Nothing new.
    Nothing,
}

#[derive(Default, Clone)]
pub struct Model(Arc<Mutex<Data>>);

impl std::fmt::Debug for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FolderPicker").finish_non_exhaustive()
    }
}

fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Model {
    pub fn available(&self) -> bool {
        lock(&self.0).request.is_some()
    }

    #[cfg(any(feature = "hosted", all(test, feature = "mister")))]
    pub fn configure(&self, request: Request) {
        lock(&self.0).request = Some(request);
    }

    #[cfg(any(feature = "hosted", all(test, feature = "mister")))]
    pub fn update(&self, revision: u64, state: State, saved: u32) -> Option<Reported> {
        let mut data = lock(&self.0);
        if !data.rules.update(revision, state, saved) {
            return None;
        }
        let last = data.reported.replace((state, saved));
        let repeated = last.is_some_and(|(before, held)| before == state && saved <= held);
        Some(match state {
            State::Saved if !repeated => {
                data.rules.settled();
                Reported::NewFolder
            }
            State::Cancelled | State::Denied | State::Failed if !repeated => Reported::NoFolder,
            _ => Reported::Nothing,
        })
    }

    #[cfg(any(feature = "hosted", all(test, feature = "mister")))]
    pub fn configure_remove(&self, remove: Remove) {
        lock(&self.0).remove = Some(remove);
    }

    #[cfg(any(feature = "hosted", all(test, feature = "mister")))]
    pub fn set_folders(&self, folders: Vec<Folder>) {
        lock(&self.0).folders = Some(folders);
    }

    /// The folders, or `None` until the host has said.
    pub fn listed(&self) -> Option<Vec<Folder>> {
        lock(&self.0).folders.clone()
    }

    pub fn folders(&self) -> Vec<Folder> {
        lock(&self.0).folders.clone().unwrap_or_default()
    }

    /// Whether the host has said which folders it holds.
    pub fn known(&self) -> bool {
        lock(&self.0).folders.is_some()
    }

    /// Whether the host said it holds no folder at all.
    pub fn known_empty(&self) -> bool {
        lock(&self.0).folders.as_ref().is_some_and(Vec::is_empty)
    }

    /// Whether the host can take a folder back.
    pub fn can_remove(&self) -> bool {
        lock(&self.0).remove.is_some()
    }

    pub fn remove(&self, id: u32) -> bool {
        let remove = lock(&self.0).remove.clone();
        let gone = remove.is_some_and(|remove| remove(id));
        if gone {
            let mut data = lock(&self.0);
            data.rules.removed();
            // Gone from the list at once; the host confirms with its own.
            if let Some(folders) = &mut data.folders {
                folders.retain(|folder| folder.id != id);
            }
        }
        gone
    }

    pub fn revoked(&self) -> bool {
        lock(&self.0).rules.state == State::Revoked
    }

    pub fn status(&self) -> (ActionStatus, u32, bool) {
        let data = lock(&self.0);
        let status = match data.rules.state {
            State::Ready => ActionStatus::FoldersReady,
            State::Opening => ActionStatus::FolderOpening,
            State::Saved => ActionStatus::FolderSaved,
            State::Cancelled => ActionStatus::FolderCancelled,
            State::Denied => ActionStatus::FolderDenied,
            State::Failed => ActionStatus::FolderFailed,
            State::Revoked => ActionStatus::FolderRevoked,
        };
        (status, data.rules.saved, data.rules.state == State::Opening)
    }
}

pub fn request(ctx: &Ctx, app: &App) {
    let callback = {
        let mut data = lock(&ctx.folders.0);
        let Some(callback) = data.request.clone() else {
            return;
        };
        if !data.rules.begin() {
            return;
        }
        callback
    };
    crate::input::stop_repeat(ctx);
    if !callback() {
        lock(&ctx.folders.0).rules.state = State::Failed;
    }
    crate::settings::refresh(ctx, app);
}
