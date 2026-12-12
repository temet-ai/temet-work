use crate::daemon::Watch;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colour {
    Green,
    Blue,
    Red,
    Amber,
    Body,
    Off,
    Cut,
    Unlit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Light {
    Current,
    Reading,
    Failed,
    Held,
    Unknown,
}

pub fn freshness(watch: Watch, now_ms: u64) -> Light {
    if watch.failed_ms.is_some() {
        Light::Failed
    } else if watch.reading
        || watch
            .last_read_ms
            .is_some_and(|at| now_ms.saturating_sub(at) < 1_200)
    {
        Light::Reading
    } else if watch.last_read_ms.is_some() {
        Light::Current
    } else {
        Light::Unknown
    }
}

pub fn rack(state: Light, beat: u64) -> [(Colour, f32); 6] {
    use Colour::*;
    match state {
        Light::Failed => [(Red, 1.); 6],
        Light::Current => [(Green, 1.); 6],
        Light::Reading => {
            let pair = |on| if on { (1., 0.15) } else { (0.15, 1.) };
            let (a, other_a) = pair(beat.is_multiple_of(2));
            let (b, other_b) = pair(beat % 4 < 2);
            [
                (Green, a),
                (Blue, b),
                (Green, other_a),
                (Blue, other_b),
                (Green, other_a),
                (Blue, a),
            ]
        }
        _ => [(Unlit, 1.); 6],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eyes {
    Open(i8),
    Shut,
    Half,
    Cross,
    Unlit,
}

pub fn eyes(state: Light, beat: u64) -> Eyes {
    match state {
        Light::Current => Eyes::Open(0),
        Light::Reading => {
            [Eyes::Open(0), Eyes::Open(-2), Eyes::Shut, Eyes::Open(2)][(beat % 4) as usize]
        }
        Light::Held => Eyes::Half,
        Light::Failed => Eyes::Cross,
        Light::Unknown => Eyes::Unlit,
    }
}

pub fn account(failing: bool, limited: bool) -> Colour {
    if failing {
        Colour::Red
    } else if limited {
        Colour::Amber
    } else {
        Colour::Green
    }
}

pub fn machine(reached: usize, total: usize) -> Colour {
    if reached == 0 {
        Colour::Red
    } else if reached < total {
        Colour::Amber
    } else {
        Colour::Green
    }
}
