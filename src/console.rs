use laravel::console::{Console, clap};
use laravel::container::{Inject, Registrar};

use crate::{PluginKit, Status};

pub(crate) fn register(app: &mut Registrar) {
    app.commands().add::<List>();
    app.commands().add::<Install>();
    app.commands().add::<Enable>();
    app.commands().add::<Disable>();
    app.commands().add::<Uninstall>();
}

/// List the plugins and whether each is installed and on.
#[derive(clap::Parser)]
#[command(name = "plugin:list")]
struct List;

#[laravel::console::command]
impl List {
    async fn handle(self, kit: Inject<PluginKit>, console: &mut Console) -> laravel::Result<()> {
        for plugin in kit.list().await? {
            let status = match plugin.status {
                Status::Available => "available",
                Status::Disabled => "off",
                Status::Enabled => "on",
            };
            console.line(format!(
                "{:<24} {:<10} {} {}",
                plugin.key, status, plugin.name, plugin.version
            ));
        }

        Ok(())
    }
}

/// Install a plugin and turn it on.
#[derive(clap::Parser)]
#[command(name = "plugin:install")]
struct Install {
    /// The plugin's key, as `plugin:list` shows it.
    key: String,
}

#[laravel::console::command]
impl Install {
    async fn handle(self, kit: Inject<PluginKit>, console: &mut Console) -> laravel::Result<()> {
        report(console, &self.key, "installed", kit.install(&self.key).await)
    }
}

/// Turn an installed plugin on.
#[derive(clap::Parser)]
#[command(name = "plugin:enable")]
struct Enable {
    key: String,
}

#[laravel::console::command]
impl Enable {
    async fn handle(self, kit: Inject<PluginKit>, console: &mut Console) -> laravel::Result<()> {
        report(console, &self.key, "turned on", kit.enable(&self.key).await)
    }
}

/// Turn a plugin off and keep its settings.
#[derive(clap::Parser)]
#[command(name = "plugin:disable")]
struct Disable {
    key: String,
}

#[laravel::console::command]
impl Disable {
    async fn handle(self, kit: Inject<PluginKit>, console: &mut Console) -> laravel::Result<()> {
        report(console, &self.key, "turned off", kit.disable(&self.key).await)
    }
}

/// Uninstall a plugin and forget its settings.
#[derive(clap::Parser)]
#[command(name = "plugin:uninstall")]
struct Uninstall {
    key: String,
}

#[laravel::console::command]
impl Uninstall {
    async fn handle(self, kit: Inject<PluginKit>, console: &mut Console) -> laravel::Result<()> {
        report(console, &self.key, "uninstalled", kit.uninstall(&self.key).await)
    }
}

fn report(console: &mut Console, key: &str, done: &str, outcome: Result<(), crate::Problem>) -> laravel::Result<()> {
    match outcome {
        Ok(()) => {
            console.line(format!("The plugin `{key}` is {done}."));
            Ok(())
        }
        Err(crate::Problem::Failed(error)) => Err(error),
        Err(problem) => Err(laravel::Error::msg(problem.to_string())),
    }
}
