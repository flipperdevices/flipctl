//! Checks every component: its description, how it is built,
//! and the links of the docs. Changes nothing. Run from the root of the repository,
//! see docs/ui/tools/component_check.md.

mod description;
mod design;
mod links;

use std::process::ExitCode;

fn main() -> ExitCode {
    println!("Description\n");
    let described = description::run();
    println!("\nDesign\n");
    let built = design::run();
    println!("\nLinks\n");
    let linked = links::run();
    if described && built && linked { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
