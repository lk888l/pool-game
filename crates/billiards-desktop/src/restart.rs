//! Keep process management out of the settings editor. A successful spawn
//! inherits the working directory and the original (possibly non-UTF-8) catalog.
use std::{env, io, process::Command};

use bevy::prelude::*;

#[derive(Event)]
pub struct RestartGame;

#[derive(Event)]
pub struct RestartFailed;

fn launch() -> io::Result<()> {
    Command::new(env::current_exe()?)
        .args(env::args_os().skip(1))
        .spawn()?;
    Ok(())
}

pub fn relaunch(_: On<RestartGame>, mut exit: MessageWriter<AppExit>, mut commands: Commands) {
    match launch() {
        Ok(()) => {
            exit.write(AppExit::Success);
        }
        Err(error) => {
            error!("Could not reopen the game: {error}");
            commands.trigger(RestartFailed);
        }
    }
}
