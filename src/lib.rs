// SPDX-FileCopyrightText: 2026 Pijonier contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Pijonier server: it runs on the machine that hosts the dev containers, and drives them
//! for the apps and `pij`.

pub mod api;
pub mod engine;
pub mod projects;
pub mod socket;
pub mod store;
