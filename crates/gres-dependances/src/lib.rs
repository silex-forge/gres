//! Manifeste unique et outil unique des dépendances git de Silex.
//!
//! Outil de l'hôte (jamais embarqué) : chaque dépôt de Silex déclare ses
//! dépendances git dans un `dependances.toml`, et cette crate le lit, le
//! confronte à ce que le dépôt contient vraiment, mesure le retard sur
//! l'amont, avance un épinglage partout où il figure et donne l'ordre de
//! mise à jour en cascade des dépôts frères.

#![forbid(unsafe_code)]

pub mod cargo;
pub mod cli;
pub mod etat;
mod fsutil;
pub mod git;
pub mod json;
pub mod maj;
pub mod manifest;
pub mod ordre;
pub mod spdx;
pub mod verify;
