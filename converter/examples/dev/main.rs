//! The measuring tools behind the converter's constants and formats, and a few
//! to look into AC1 and EVO files with. What each does is at its file's head.
//!
//! cargo run --release --example dev -- <tool> <its arguments>
//!
//! One program for all of them: `cargo test` builds every example.

/// The tool's arguments, its name first.
fn args() -> impl Iterator<Item = String> {
    std::env::args().skip(1)
}

/// What a tool's `main` gives back.
trait Done {
    fn done(self) -> anyhow::Result<()>;
}
impl Done for () {
    fn done(self) -> anyhow::Result<()> {
        Ok(())
    }
}
impl Done for anyhow::Result<()> {
    fn done(self) -> anyhow::Result<()> {
        self
    }
}

macro_rules! tools {
    ($($name:ident)*) => {
        $(mod $name;)*

        fn main() -> anyhow::Result<()> {
            match args().next().as_deref() {
                $(Some(stringify!($name)) => $name::main().done(),)*
                _ => anyhow::bail!("which tool?{}", concat!($(" ", stringify!($name)),*)),
            }
        }
    };
}

tools! {
    aerotwins aifit aislip blanklit bumpstops carsurvey disclook dialsurvey discsurvey discsweep fieldaudit glasssurvey hands kn5depth kn5mat
    kn5mesh kn5tree kn5uv lampcorpus lenscover litsurvey meshlods needlecheck nrmcurl partsurvey pbdump physaudit propshapes
    propsteps ridetwins setupenv sounddecode srdata srrun texdensity texdiff texhdr trackprobe
    tyretwins
}
