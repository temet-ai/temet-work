//! Bracket (`.tm-sidenav-link`, SideNav): Herdr's Raster joins tab-mates with a bracket in the
//! gutter, and SideNav joins a group's agents the same way, in the project's colour: a rounded
//! corner at the group's name (`First`), a line with a tick in to each agent but the last
//! (`Mid`), and a rounded corner at the last (`Last`). Each piece sits in its row's gutter.

use gpui::{App, IntoElement, ParentElement, RenderOnce, Styled, Window, div};

use crate::components::nav::project_colour::ProjectColour;
use crate::theme::{colour, shape, size, space};

/// `.tm-sidenav-link { opacity: 0.6 }`.
const OPACITY: f32 = 0.6;

/// Which piece of the bracket a row holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    /// At the group's name: the bracket's top corner, down to the row's bottom.
    First,
    /// At an agent but the last: the line the whole row down, and a tick in at its first line.
    Mid,
    /// At the last agent: the line down to its first line, and the bottom corner in to it.
    Last,
}

impl Piece {
    /// The piece for the agent at `index` of a group of `count`.
    pub fn of_agent(index: usize, count: usize) -> Self {
        if index + 1 >= count {
            Self::Last
        } else {
            Self::Mid
        }
    }
}

#[derive(IntoElement)]
pub struct Bracket {
    piece: Piece,
    colour: ProjectColour,
}

impl Bracket {
    pub fn new(piece: Piece, colour: ProjectColour) -> Self {
        Self { piece, colour }
    }
}

impl RenderOnce for Bracket {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let line = colour::project(cx, self.colour.number());
        let link = size::nav_link(cx);
        let mid_line = size::nav_line(cx) / 2.;
        let (_, row_radius, _) = shape::nav_radii(cx);
        let el = div()
            .absolute()
            .left(space::s2(cx))
            .w(space::s4(cx))
            .opacity(OPACITY)
            .border_color(line);
        match self.piece {
            Piece::First => el
                .top(space::s1(cx) + mid_line)
                .bottom_0()
                .border_t(link)
                .border_l(link)
                .rounded_tl(row_radius),
            Piece::Mid => el.top_0().bottom_0().child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(link)
                    .bg(line)
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top(size::nav_row_pad(cx) + mid_line - link / 2.)
                            .w(space::s4(cx))
                            .h(link)
                            .bg(line),
                    ),
            ),
            Piece::Last => el
                .top_0()
                .h(size::nav_row_pad(cx) + mid_line + link / 2.)
                .border_b(link)
                .border_l(link)
                .rounded_bl(row_radius),
        }
    }
}
