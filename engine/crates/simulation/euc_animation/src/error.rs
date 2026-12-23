use thiserror::Error;

/// Errors at the animation crate's boundary. Content and user input never panic.
#[derive(Debug, Error, Clone, PartialEq)]
pub enum AnimError {
    #[error("clip skeleton {clip:#018x} != pose skeleton {pose:#018x}")]
    SkeletonMismatch { clip: u64, pose: u64 },
    #[error("graph state {0} missing after hot reload")]
    StateMissing(u16),
    #[error("ik did not converge")]
    IkDiverged,
    #[error("skeleton: {0}")]
    Skeleton(String),
    #[error("clip: {0}")]
    Clip(String),
    #[error("graph: {0}")]
    Graph(String),
    #[error("graph version {found} is not supported (this build reads {supported})")]
    GraphVersion { found: u32, supported: u32 },
    #[error("unknown parameter {0}")]
    UnknownParam(String),
    #[error("parameter {name} is {expected}, not {found}")]
    ParamKind {
        name: String,
        expected: &'static str,
        found: &'static str,
    },
    #[error("ik: {0}")]
    Ik(String),
    #[error("net state is for graph {found:#018x}, not {expected:#018x}")]
    NetGraphMismatch { expected: u64, found: u64 },
    #[error("net state: {0}")]
    NetState(String),
    #[error("motion matching: {0}")]
    Motion(String),
}
