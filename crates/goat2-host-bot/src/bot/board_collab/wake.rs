//! Committed board wake admission into a bot thread actor (split from board_collab.rs).

use goat2_contracts::ThreadId;

use super::{Refusal, conversation_bot, open_root, posted_by, prepare_from};
use crate::core::Host;

/// Prepare a committed board wake before it enters its target actor.
pub(crate) async fn admit_board_wake(
    host: &Host,
    wake: &goat2_board::BoardWake,
) -> goat2_host_core::bot::runtime::BoardWakeAdmit {
    use goat2_board::{BoardError, WakeConfirm, store::BoardStore};
    use goat2_contracts::{BoardMembersInput, BoardPrincipal, BoardReadInput};
    use goat2_host_core::bot::runtime::BoardWakeAdmit;
    use goat2_host_ports::board::AuthenticatedPrincipal;

    // Who wrote the event a delivery wakes for, and under which request key.
    enum Author {
        /// A waiter wake, or a post by a person or the host: no bot hand-off to check.
        NotABot,
        Thread(ThreadId, Option<String>),
        /// The event or its author is gone (compacted while its delivery waited): nothing to check
        /// it against, so a bot target is not woken for it.
        Unknown,
    }
    let author = if let WakeConfirm::Delivery(delivery) = &wake.confirm {
        let board = wake.board_id.clone();
        let event_id = delivery.event_id.clone();
        let found = host
            .board()
            .with_store(move |store| {
                // The event's seq from the board's index, then that one event: no journal scan.
                let Some(seq) = store.event_seq(&board, &event_id)? else {
                    return Ok(Author::Unknown);
                };
                let epoch = store.summary(&board)?.ok_or(BoardError::NotFound)?.epoch;
                let page = match store.read(
                    &AuthenticatedPrincipal::Person,
                    &BoardReadInput {
                        tail: None,
                        seqs: Vec::new(),
                        channel: None,
                        compact: false,
                        board_id: board.clone(),
                        after_seq: Some(seq.saturating_sub(1)),
                        epoch: Some(epoch),
                        limit: Some(1),
                        query: None,
                    },
                ) {
                    Ok(page) => page,
                    Err(BoardError::EventCompacted { .. }) => return Ok(Author::Unknown),
                    Err(error) => return Err(error),
                };
                let Some(event) = page.events.into_iter().find(|e| e.event_id == event_id) else {
                    return Ok(Author::Unknown);
                };
                let BoardPrincipal::Member { member_id } = event.author else {
                    return Ok(Author::NotABot);
                };
                let members = store.members(
                    &AuthenticatedPrincipal::Person,
                    &BoardMembersInput {
                        board_id: board,
                        include_inactive: true,
                    },
                )?;
                Ok(members
                    .members
                    .into_iter()
                    .find(|m| m.member_id == member_id)
                    .map_or(Author::Unknown, |m| {
                        Author::Thread(m.thread_key, event.client_request_id)
                    }))
            })
            .await;
        match found {
            Ok(author) => author,
            Err(error) => {
                tracing::warn!(%error, "board wake author unavailable");
                return BoardWakeAdmit::Hold;
            }
        }
    } else {
        Author::NotABot
    };
    // A bot's post is a hand-off of the run that wrote it, recorded when it posted ([super::note_post]);
    // without that record (the host restarted since) it is refused like any flow the host does not
    // know, never re-rooted.
    let result = match author {
        Author::Unknown => Err(Refusal::FlowUnknown),
        Author::Thread(thread, key) if conversation_bot(host, &thread).is_some() => {
            match key.and_then(|key| posted_by(host, &wake.board_id, &key, &thread)) {
                Some((run, standing)) => {
                    let (to, request) = (&wake.thread, &wake.request_id);
                    prepare_from(host, &thread, &run, to, request, true, standing)
                }
                None => Err(Refusal::FlowUnknown),
            }
        }
        Author::Thread(..) | Author::NotABot => open_root(host, &wake.thread, &wake.request_id),
    };
    // A wake that also answers a parked board.wait ([goat2_board::merge_wakes]) still wakes the
    // thread as that waiter's own wake would, so the waiter is never closed without a wake.
    let result = match result {
        Err(refusal) if !matches!(refusal, Refusal::Unavailable(_)) && wake.wakes_waiter() => {
            open_root(host, &wake.thread, &wake.request_id)
        }
        other => other,
    };
    match result {
        Ok(ticket) => BoardWakeAdmit::Deliver(ticket.map(|ticket| {
            Box::new(ticket) as Box<dyn goat2_host_core::bot::runtime::BoardWakeTicket>
        })),
        Err(Refusal::Unavailable(error)) => {
            tracing::warn!(%error, "board wake admission unavailable");
            BoardWakeAdmit::Hold
        }
        Err(refusal) => {
            tracing::info!(kind = refusal.code(), "board wake refused");
            BoardWakeAdmit::Drop
        }
    }
}
