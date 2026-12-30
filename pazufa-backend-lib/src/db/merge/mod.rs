pub mod candidates;
pub mod execute;

#[derive(Debug, strum_macros::IntoStaticStr)]
pub enum MatchState<T> {
    Ambiguous(Vec<T>),
    ExactlyOne(T),
    NoMatch,
}
