use crate::adapter::PackageAdapter;

pub mod brew;
pub mod cargo;
pub mod choco;
pub mod composer;
pub mod conda;
pub mod dotnet;
pub mod gems;
pub mod mas;
pub mod npm;
pub mod pipx;
pub mod pnpm;
pub mod psgallery;
pub mod rustup;
pub mod scoop;
pub mod uv;
pub mod winget;

/// Registry. Add new adapters here; the core needs no other change.
pub fn all() -> Vec<Box<dyn PackageAdapter>> {
    vec![
        Box::new(winget::Winget),
        Box::new(brew::Brew),
        Box::new(npm::NpmGlobal),
        Box::new(pnpm::PnpmGlobal),
        Box::new(pipx::Pipx),
        Box::new(uv::UvTool),
        Box::new(choco::Chocolatey),
        Box::new(scoop::Scoop),
        Box::new(psgallery::PsGallery),
        Box::new(mas::Mas),
        Box::new(rustup::Rustup),
        Box::new(cargo::CargoInstalled),
        Box::new(conda::Conda),
        Box::new(dotnet::DotnetTools),
        Box::new(gems::Gems),
        Box::new(composer::ComposerGlobal),
    ]
}
