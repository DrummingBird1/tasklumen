//! Answers the questions that somebody asks once.

pub(crate) mod columns;
mod details;
pub(crate) mod image_meta;
mod lockers;
mod manifest;
mod names;
pub(crate) mod path_filter;
pub(crate) mod ports;
mod service_config;
pub(crate) mod startup;
mod wifi;

use crate::{
    collect::identity,
    shared::{Question, Shared},
    win::{refused, take_error_number},
};
use tasklumen_core::model::{Answer, Consumer, Found, Query, Refused, Why};
use windows::{
    Win32::Foundation::ERROR_GEN_FAILURE,
    core::{Error, HRESULT},
};

/// Gives one or more answers. The last one says that it is done.
///
/// If one question takes longer than half a minute, its thread counts as stuck: another one takes
/// over, and whoever asked hears that it failed. So a long search needs a limit of its own.
pub(crate) fn answer(question: &Question, shared: &Shared) {
    let asked = Asked { question, shared };
    let result = match &question.query {
        Query::FileLockers {
            path,
            network_ok,
            below,
        } => {
            // A program cannot agree for the user.
            let network_ok = *network_ok && question.consumer == Consumer::Window;
            lockers::find(path, network_ok, *below, &asked)
        }
        Query::PortOwners { port, proto } => ports::owners(*port, *proto),
        Query::ProcDetails(id) => details::read(*id, shared),
        Query::ServiceConfig(name) => service_config::read(name),
        Query::StartupItems => startup::items(shared),
        Query::Icon { of, size } => identity::icon(of, *size, shared).map(Found::Icon),
        Query::WiFi(nic) => wifi::read(*nic),
    };
    shared.answer(question.id, Answer { done: true, result });
}

/// What to say to somebody whose question has no answer. The number is that of the last error on this
/// thread.
pub(crate) fn failed(why: Why) -> Refused {
    let number = take_error_number().filter(|_| why != Why::AccessDenied);
    match number {
        _ if why == Why::AccessDenied => Refused::AccessDenied,
        Some(number) => refused(&Error::from_hresult(HRESULT(number.cast_signed()))),
        None => Refused::Failed(ERROR_GEN_FAILURE.0),
    }
}

/// For a question whose answer grows.
struct Asked<'a> {
    question: &'a Question,
    shared: &'a Shared,
}

impl Asked<'_> {
    /// Shows all that is known so far. More follows.
    fn so_far(&self, found: Found) {
        let answer = Answer {
            done: false,
            result: Ok(found),
        };
        self.shared.answer(self.question.id, answer);
    }

    /// `false`: nobody waits for the answer any more.
    fn still_wanted(&self) -> bool {
        self.shared.still_wanted(self.question.id)
    }
}
