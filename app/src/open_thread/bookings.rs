//! The booking and account cards of the thread on screen: which bodies
//! the store is asked about, and which message holds the cards.

use std::sync::Arc;

use mailrs_client::render::cards::Card;
use mailrs_domain::MessageBody;

use super::OpenThread;

impl OpenThread {
    /// The bodies that arrived, by message id, oldest message first.
    pub fn loaded_bodies(&self) -> Vec<(String, Arc<MessageBody>)> {
        self.messages
            .iter()
            .filter_map(|meta| {
                let body = self.bodies.get(&meta.id)?.as_ref().ok()?;
                Some((meta.id.clone(), Arc::clone(body)))
            })
            .collect()
    }

    /// Puts the cards in the message `message_id`, or takes them out with
    /// none. The next [`Self::page`] patches the article that gains or loses
    /// them.
    pub fn take_cards(&mut self, message_id: String, cards: Vec<Card>) {
        self.cards = (!cards.is_empty()).then_some((message_id, cards));
    }

    /// Takes booking `id` off the page: the reader said it was them.
    /// Answers whether the page held it.
    pub fn hide_card(&mut self, id: i64) -> bool {
        let Some((_, cards)) = self.cards.as_mut() else {
            return false;
        };
        let before = cards.len();
        cards.retain(|card| card.id != id);
        let gone = cards.len() != before;
        if cards.is_empty() {
            self.cards = None;
        }
        gone
    }

    /// The cards `message_id` carries.
    pub(super) fn cards_of(&self, message_id: &str) -> &[Card] {
        match &self.cards {
            Some((at, cards)) if at == message_id => cards,
            _ => &[],
        }
    }
}
