//! Bounded session transcript. Never shared across lab instances.
use serde::Serialize;
use std::collections::VecDeque;
use umi::Event;

#[derive(Clone, Serialize)]
pub struct Line {
    pub mine: bool,
    pub id: String,
    pub text: String,
    pub seq: Option<i64>,
    pub ticket: Option<i64>,
    pub state: String,
}
#[derive(Default)]
pub struct History(VecDeque<Line>);
impl History {
    pub fn snapshot(&self) -> Vec<Line> {
        self.0.iter().cloned().collect()
    }
    pub fn record(
        &mut self,
        event: &Event,
        mine: bool,
        seq: Option<i64>,
        ticket: Option<i64>,
        state: &str,
    ) -> Line {
        if let Some(existing) = self
            .0
            .iter()
            .find(|l| l.mine == mine && if mine { l.id == event.id } else { l.seq == seq })
        {
            return existing.clone();
        }
        let line = Line {
            mine,
            id: event.id.clone(),
            text: event.text.clone(),
            seq,
            ticket,
            state: state.into(),
        };
        if self.0.len() >= 500 {
            self.0.pop_front();
        }
        self.0.push_back(line.clone());
        line
    }
    pub fn ticket(&mut self, ticket: i64, seq: Option<i64>, state: &str) {
        if let Some(line) = self
            .0
            .iter_mut()
            .find(|l| l.mine && l.ticket == Some(ticket) && l.seq.is_none())
        {
            line.seq = seq;
            line.state = if seq.is_some() { "Pending" } else { state }.into();
        }
    }
    pub fn receipt(&mut self, seq: i64, state: &str) {
        if let Some(line) = self
            .0
            .iter_mut()
            .find(|l| l.mine && l.seq == Some(seq) && l.state == "Pending")
        {
            line.state = state.into();
        }
    }
}
#[test]
fn transcript_survives_retries_and_keeps_directions_separate() {
    let mut h = History::default();
    let m = Event {
        id: "same".into(),
        text: "test".into(),
        to: "a@orbit".into(),
    };
    h.record(&m, true, None, Some(1), "Queued");
    h.record(&m, false, Some(1), None, "Received");
    h.record(&m, false, Some(1), None, "Received");
    h.ticket(1, Some(7), "Submitted");
    h.receipt(7, "Accepted");
    h.receipt(7, "Pending");
    h.ticket(1, None, "Queued");
    let old = h.record(&m, true, None, Some(1), "Queued");
    assert_eq!(old.state, "Accepted");
    assert_eq!(old.seq, Some(7));
    assert_eq!(h.snapshot().len(), 2);
    assert_eq!(h.snapshot()[1].state, "Received");
}

#[test]
fn retains_newest_five_hundred_and_isolates_sessions() {
    let mut h = History::default();
    for n in 1..=501 {
        h.record(
            &Event {
                id: n.to_string(),
                to: "a@orbit".into(),
                text: "hello".into(),
            },
            false,
            Some(n),
            None,
            "Received",
        );
    }
    let lines = h.snapshot();
    assert_eq!(lines.len(), 500);
    assert_eq!(lines.first().unwrap().seq, Some(2));
    assert_eq!(lines.last().unwrap().seq, Some(501));
    assert!(History::default().snapshot().is_empty());
}
