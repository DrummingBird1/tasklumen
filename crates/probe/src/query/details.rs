//! Everything about one process.

use super::{columns, image_meta, path_filter::LocalPath};
use crate::{shared::Shared, win::services::Services};
use std::sync::Arc;
use tasklumen_core::model::{Found, ProcDetails, ProcId, Refused, Sig, Why};

/// [`Found::Process`].
pub(super) fn read(id: ProcId, shared: &Shared) -> Result<Found, Refused> {
    let slow = columns::all_about(id, shared).ok_or(Refused::Ended)?;
    let services = Services::open().and_then(|services| services.all());
    let services = services.unwrap_or_default().into_iter();
    let path = slow
        .path
        .value()
        .and_then(|path| LocalPath::check(path).ok());
    let image = match &path {
        Some(path) => image_meta::read(path),
        None => Err(Why::AccessDenied),
    };
    let words = |words: fn(&image_meta::ImageMeta) -> &Option<Arc<str>>| match &image {
        Ok(image) => Sig::from_option(words(image).clone(), Why::NotSupported),
        Err(why) => Sig::Unavailable(*why),
    };
    Ok(Found::Process(Box::new(ProcDetails {
        id,
        services: services
            .filter(|service| service.pid == id.pid)
            .map(|service| service.display_name.into())
            .collect(),
        version: words(|image| &image.version),
        product: words(|image| &image.product),
        slow,
    })))
}
