//! Setting Plutos up for a business (SPEC-0037, ADR-0054), slice 1: an ask
//! in the thread, the website question, a yes before reading, and a kit of
//! templates set up only with a second yes.

pub mod details;
pub mod fill;
pub mod html;
pub mod kit;
pub mod site;
pub mod tool;

use std::sync::Arc;

use uuid::Uuid;

use crate::ipc::Response;
use crate::service::Service;
use site::Fetcher;

/// The setup flow's state, and how it reads sites.
pub struct BusinessSetup {
    #[allow(dead_code)]
    fetcher: Arc<dyn Fetcher>,
}

impl BusinessSetup {
    pub fn new(fetcher: Arc<dyn Fetcher>) -> Self {
        BusinessSetup { fetcher }
    }
}

impl Service {
    pub fn with_business(mut self, setup: Arc<BusinessSetup>) -> Service {
        self.business = Some(setup);
        self
    }

    /// The answer when `text` is part of the business setup.
    pub(crate) async fn business_ask(&self, _text: &str) -> Option<Response> {
        None
    }

    /// The answer to a yes to one of the setup's own questions.
    pub(crate) async fn business_approve(&self, _id: Uuid) -> Option<Response> {
        None
    }

    /// True when `id` was one of the setup's questions (now dropped).
    pub(crate) fn business_decline(&self, _id: Uuid) -> bool {
        false
    }
}
