use xila::{
    file_system::{AccessFlags, Kind, Permission},
    io_error, log,
    task::{
        TaskIdentifier,
        power::{self, Policy},
    },
    users::UserIdentifier,
    virtual_file_system::{File, VirtualFileSystem},
};

const PATH: &str = "/configuration/system/power.json";
const MAXIMUM_SIZE: usize = 128;

#[derive(miniserde::Deserialize)]
struct Configuration {
    policy: u8,
}

pub(crate) async fn apply(file_system: &VirtualFileSystem, task: TaskIdentifier) {
    match load(file_system, task).await {
        Ok(policy) => power::set_policy(policy),
        Err(error) => log::warning!("Power: cannot read {PATH} ({error})"),
    }
}

async fn load(file_system: &VirtualFileSystem, task: TaskIdentifier) -> io_error::Result<Policy> {
    let mut file = File::open(file_system, task, PATH, AccessFlags::Read.into()).await?;
    let result = async {
        let statistics = file.get_statistics().await?;
        if statistics.kind != Kind::File {
            return Err(io_error::Kind::InvalidData);
        }
        let permissions = statistics.permissions;
        if statistics.user != UserIdentifier::ROOT
            || permissions.get_group().contains(Permission::Write)
            || permissions.get_others().contains(Permission::Write)
        {
            return Err(io_error::Kind::PermissionDenied);
        }

        let mut contents = [0; MAXIMUM_SIZE + 1];
        let mut length = 0;
        while length < contents.len() {
            let count = file.read(&mut contents[length..]).await?;
            if count == 0 {
                let text = core::str::from_utf8(&contents[..length])
                    .map_err(|_| io_error::Kind::InvalidData)?;
                let configuration: Configuration =
                    miniserde::json::from_str(text).map_err(|_| io_error::Kind::InvalidData)?;
                return match configuration.policy {
                    0 => Ok(Policy::Disabled),
                    1 => Ok(Policy::LightSleep),
                    _ => Err(io_error::Kind::InvalidData),
                };
            }
            length += count;
        }
        Err(io_error::Kind::InvalidData)
    }
    .await;
    let closed = file.close(file_system).await;
    result.and_then(|policy| closed.map(|()| policy))
}
