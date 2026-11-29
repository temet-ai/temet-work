//! A project's colour in the navigation column: one of five, by its place down the column.

/// One of the five project colours, `--tm-project-1` to `-5`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectColour {
    One,
    Two,
    Three,
    Four,
    Five,
}

impl ProjectColour {
    /// The colour of the nth project down SideNav's column, counting from 0: n mod 5 + 1, so
    /// neighbours differ.
    pub fn nth(n: usize) -> Self {
        match n % 5 {
            0 => Self::One,
            1 => Self::Two,
            2 => Self::Three,
            3 => Self::Four,
            _ => Self::Five,
        }
    }

    /// Its number, from 1 to 5.
    pub fn number(self) -> u8 {
        match self {
            Self::One => 1,
            Self::Two => 2,
            Self::Three => 3,
            Self::Four => 4,
            Self::Five => 5,
        }
    }
}
