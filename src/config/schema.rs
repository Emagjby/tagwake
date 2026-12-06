use toml::{Table, Value};

pub struct Config {
    pub staging: DeploymentConfig,
    pub production: DeploymentConfig,
    pub tag_publishing: TagPublishingConfig,
}

pub struct DeploymentConfig {
    pub ssh_destination: String,
    pub remote_directory: String,
    pub deploy_command: String,
    pub verify_command: String,
}

pub struct TagPublishingConfig {
    pub remote: String,
}

impl Config {
    pub(super) fn from_table(mut table: Table) -> Result<Self, String> {
        let staging = take_table(&mut table, "staging");
        let production = take_table(&mut table, "production");
        let tag_publishing = take_table(&mut table, "tag_publishing");
        reject_unknown(&table, "")?;

        Ok(Self {
            staging: DeploymentConfig::from_table(staging?, "staging.")?,
            production: DeploymentConfig::from_table(production?, "production.")?,
            tag_publishing: TagPublishingConfig::from_table(tag_publishing?)?,
        })
    }
}

impl DeploymentConfig {
    fn from_table(mut table: Table, prefix: &str) -> Result<Self, String> {
        let ssh_destination = take_string(&mut table, prefix, "ssh_destination");
        let remote_directory = take_string(&mut table, prefix, "remote_directory");
        let deploy_command = take_string(&mut table, prefix, "deploy_command");
        let verify_command = take_string(&mut table, prefix, "verify_command");
        reject_unknown(&table, prefix)?;

        Ok(Self {
            ssh_destination: ssh_destination?,
            remote_directory: remote_directory?,
            deploy_command: deploy_command?,
            verify_command: verify_command?,
        })
    }
}

impl TagPublishingConfig {
    fn from_table(mut table: Table) -> Result<Self, String> {
        let prefix = "tag_publishing.";
        let remote = take_string(&mut table, prefix, "remote");
        reject_unknown(&table, prefix)?;

        Ok(Self { remote: remote? })
    }
}

fn take_table(table: &mut Table, key: &str) -> Result<Table, String> {
    match table.remove(key) {
        Some(Value::Table(section)) => Ok(section),
        Some(value) => Err(format!(
            "Field `{key}` must be a table. Found {}.",
            value.type_str()
        )),
        None => Err(format!("Missing required table `{key}`.")),
    }
}

fn take_string(table: &mut Table, prefix: &str, key: &str) -> Result<String, String> {
    match table.remove(key) {
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(value),
        Some(Value::String(_)) => Err(format!("Field `{prefix}{key}` must not be blank.")),
        Some(value) => Err(format!(
            "Field `{prefix}{key}` must be a string. Found {}.",
            value.type_str()
        )),
        None => Err(format!("Missing required field `{prefix}{key}`.")),
    }
}

fn reject_unknown(table: &Table, prefix: &str) -> Result<(), String> {
    match table.keys().next() {
        Some(key) => Err(format!("Unknown field `{prefix}{key}`.")),
        None => Ok(()),
    }
}
