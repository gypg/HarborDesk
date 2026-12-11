//! Windowless integration of the actual QPC collector and JSONL writer.
//! These are CONSTRUCTED events; no DXGI/USER32 rendering is performed.
mod frame_probe;
use frame_probe as p;
use std::sync::mpsc;

fn wait(ticket: p::Token) {
    p::clock(ticket, "wait_begin", 0);
    p::clock(ticket, "vblank_begin", 0);
    p::clock(ticket, "vblank_end", 0);
    p::clock(ticket, "wait_end", 1);
    p::clock(ticket, "gate_lock_begin", 0);
    p::clock(ticket, "gate_lock_end", 0);
}

fn render(ticket: p::Token, entered: impl FnOnce()) {
    let _frame = p::scope(ticket, "frame_enter", "frame_exit", 0);
    entered();
    p::span("consume_begin", "consume_end").end(1);
    let _advance = p::span("advance_begin", "advance_end");
    p::span("step_begin", "step_end").end(1);
    p::span("refresh_begin", "refresh_end").end(0);
    let _update = p::span("update_begin", "update_end");
    let _paint = p::paint_scope();
    {
        let _draw = p::span("draw_begin", "draw_end");
        p::span("resize_begin", "resize_end").end(0);
        {
            let _painter = p::span("painter_begin", "painter_end");
            p::span("end_draw_begin", "end_draw_end").end(0);
        }
        p::span("present_begin", "present_end").end(0);
        {
            let _sample = p::span("sample_begin", "sample_end");
            p::mark("queries_skipped", 1);
        }
    }
    p::mark("backend_dxgi", 0);
}

fn main() {
    let path =
        std::env::var_os("HARBORDOCK_STAGE_TRACE").expect("set a NEW synthetic trace output");
    p::init().unwrap();
    p::mark("constructed_events", 1);
    p::phase(1);
    p::mark("interactive_begin", 0);
    p::mark("clock_create", 0);
    let generation = p::Token {
        generation: 7,
        ticket: 0,
    };
    p::ui(generation, "clock_active", 0);
    let (send, receive) = mpsc::channel();
    let (ack, acknowledge) = mpsc::channel();
    let (gate_release, gate_released) = mpsc::channel();
    let (stop, stopped) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let first = p::token(7);
        wait(first);
        p::clock(first, "ticket_accept", 0);
        p::clock(first, "post_begin", 0);
        send.send(first).unwrap();
        // FRAME may enter before PostMessage returns. Its Gate consume must
        // wait until the worker has returned from PostMessage and unlocked.
        acknowledge.recv().unwrap();
        p::clock(first, "post_end", 1);
        gate_release.send(()).unwrap();
        for reason in [8, 4, 2] {
            let discarded = p::token(7);
            wait(discarded);
            p::clock(discarded, "ticket_reject", reason);
        }
        let cancelled = p::token(7);
        wait(cancelled);
        p::clock(cancelled, "ticket_accept", 0);
        p::clock(cancelled, "post_begin", 0);
        p::clock(cancelled, "post_end", 1);
        send.send(cancelled).unwrap();
        p::clock(generation, "idle_wait_begin", 0);
        stopped.recv().unwrap();
        p::clock(generation, "idle_wait_end", 0);
        p::clock(generation, "worker_exit", 0);
    });
    render(receive.recv().unwrap(), || {
        ack.send(()).unwrap();
        gate_released.recv().unwrap();
    });
    let cancelled = receive.recv().unwrap();
    p::ui(cancelled, "pending_cancel", 1);
    p::ui(generation, "clock_idle", 0);
    {
        let _stale = p::scope(cancelled, "frame_enter", "frame_exit", 0);
        p::span("consume_begin", "consume_end").end(0);
    }
    p::mark("window_destroy", 0);
    p::mark("clock_stop", 0);
    p::mark("clock_join_begin", 0);
    stop.send(()).unwrap();
    worker.join().unwrap();
    p::mark("clock_join_end", 0);
    // The reservation exists, but none of the event loop touched its bytes.
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);
    p::finish(true).unwrap();
    assert!(std::fs::metadata(&path).unwrap().len() > 0);
    println!("CONSTRUCTED_QPC_HANDOFF_COMPLETE no windows or rendering were created");
}
