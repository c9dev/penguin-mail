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

    /// Takes booking `id`'s card off the page and gives it back with the
    /// message that carries it, for a report that Undo may put back.
    pub fn take_card(&mut self, id: i64) -> Option<(String, Card)> {
        let (message, cards) = self.cards.as_mut()?;
        let at = cards.iter().position(|card| card.id == id)?;
        let card = cards.remove(at);
        let message = message.clone();
        if cards.is_empty() {
            self.cards = None;
        }
        Some((message, card))
    }

    /// Puts a card taken by [`Self::take_card`] back on its message, at the
    /// front, since a message holds few.
    pub fn restore_card(&mut self, message_id: String, card: Card) {
        if !self.messages.iter().any(|m| m.id == message_id) {
            return;
        }
        match &mut self.cards {
            Some((at, cards)) if *at == message_id => cards.insert(0, card),
            _ => self.cards = Some((message_id, vec![card])),
        }
    }

    /// The id and version of the first card on the page, for the demo's
    /// screenshot hook.
    pub fn first_card(&self) -> Option<(i64, i64)> {
        let (_, cards) = self.cards.as_ref()?;
        cards.first().map(|c| (c.id, c.booking.version_at))
    }

    /// Notes that booking `id`'s calendar events are now filed from
    /// version `synced`, or gone with `None`. Answers whether the page held it.
    pub fn card_synced(&mut self, id: i64, synced: Option<i64>) -> bool {
        let card = self
            .cards
            .as_mut()
            .and_then(|(_, cards)| cards.iter_mut().find(|card| card.id == id));
        card.map(|card| card.synced = synced).is_some()
    }

    /// The cards `message_id` carries.
    pub(super) fn cards_of(&self, message_id: &str) -> &[Card] {
        match &self.cards {
            Some((at, cards)) if at == message_id => cards,
            _ => &[],
        }
    }
}
