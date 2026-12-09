enum Event {
    Idle,
    Value(i32),
}

fn score(event: Event) -> i32 {
    match event {
        Event::Idle => 0,
        Event::Value(number) => number - (6 - 2),
    }
}

fn main() {
    assert_eq!(score(Event::Idle), 0);
    println!("{}", score(Event::Value(9)));
}
