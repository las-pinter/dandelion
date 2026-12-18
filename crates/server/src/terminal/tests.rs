use uuid::Uuid;

use super::{OpenTerminalRequest, Terminals, UNATTACHED_TTL_SECS, stale};

#[test]
fn unattached_shells_age_out() {
    assert!(!stale(true, 0, 10_000), "an attached shell is never reaped");
    assert!(!stale(false, 100, 100 + UNATTACHED_TTL_SECS - 1));
    assert!(stale(false, 100, 100 + UNATTACHED_TTL_SECS));
    assert!(stale(false, 100, 100 + 3_600));
}

fn open(terminals: &Terminals) -> Uuid {
    let info = terminals
        .open(&OpenTerminalRequest {
            cols: None,
            rows: None,
        })
        .expect("a shell opens");
    Uuid::parse_str(&info.id).expect("terminal id")
}

#[test]
fn an_attachment_holds_the_terminal_until_it_is_dropped() {
    let terminals = Terminals::default();
    let id = open(&terminals);
    let terminal = terminals.get(id).expect("open terminal");

    let attachment = terminal.try_attach().expect("a fresh terminal is free");
    assert!(terminal.try_attach().is_none(), "one socket at a time");

    drop(attachment);
    assert!(terminal.try_attach().is_some());

    terminals.close(id).expect("close");
}

#[test]
fn a_dropped_upgrade_callback_frees_the_terminal() {
    let terminals = Terminals::default();
    let id = open(&terminals);
    let terminal = terminals.get(id).expect("open terminal");
    let attachment = terminal.try_attach().expect("a fresh terminal is free");

    // A failed HTTP upgrade drops the `on_upgrade` callback without running
    // it; the claim it owns must go with it.
    let callback = move || drop(attachment);
    drop(callback);

    assert!(
        terminal.try_attach().is_some(),
        "the terminal must not stay busy after a failed upgrade"
    );
    terminals.close(id).expect("close");
}
