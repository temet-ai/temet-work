//! A person's refine (`temet-work refine`): an issue's title, the checks the
//! person holds it to, and a send to a refiner. `docs/commands.md` says what a
//! send does at each stage; [`World::apply`] carries it out.

pub use temet_work_model::refine::title;
