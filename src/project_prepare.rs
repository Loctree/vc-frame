//! Native folder selection crosses into the existing selected-runtime workspace
//! owner here. Frame validates the returned destination, but never allocates WES
//! identities, chooses a collision fallback, or creates a replacement itself.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use zellij_utils::{
    cli::{CliArgs, PrepareProjectCli},
    consts::{ZELLIJ_CACHE_DIR, ZELLIJ_SOCK_DIR},
    data::LayoutInfo,
    input::{config::Config, layout::Layout},
    sessions::{SocketOwnership, probe_socket_ownership, validate_session_name},
};

const ADMISSION_SCHEMA: &str = "vc-frame.project-admission.v1";

#[derive(Debug, Deserialize, Serialize)]
struct Admission {
    schema: String,
    session_name: String,
    session_incarnation: String,
    socket_dir: String,
    workspace_root: String,
    workspace_id: String,
    workspace_instance_id: String,
    session_id: String,
    build_id: String,
}

struct SelectedRuntime {
    root: PathBuf,
    python: PathBuf,
    frame_entry: PathBuf,
}

#[derive(Deserialize)]
struct OwnerAdmission {
    native_session_name: String,
    session_incarnation: String,
    socket_dir: String,
    #[serde(rename = "VIBECRAFTED_OPERATOR_SESSION")]
    operator_session: String,
    #[serde(rename = "VIBECRAFTED_WORKSPACE_ROOT")]
    workspace_root: String,
    #[serde(rename = "VIBECRAFTED_WORKSPACE_ID")]
    workspace_id: String,
    #[serde(rename = "VIBECRAFTED_WORKSPACE_INSTANCE_ID")]
    workspace_instance_id: String,
    #[serde(rename = "VIBECRAFTED_SESSION_ID")]
    session_id: String,
    #[serde(rename = "VIBECRAFTED_BUILD_ID")]
    build_id: String,
}

pub(crate) fn prepare(opts: &CliArgs, request: &PrepareProjectCli) -> i32 {
    match prepare_project(opts, request) {
        Ok(admission) => match serde_json::to_string(&admission) {
            Ok(json) => {
                println!("{json}");
                0
            },
            Err(error) => {
                eprintln!("Project could not be opened: {error}");
                1
            },
        },
        Err(error) => {
            eprintln!("Project could not be opened: {error}");
            1
        },
    }
}

fn prepare_project(opts: &CliArgs, request: &PrepareProjectCli) -> Result<Admission, String> {
    let runtime = selected_runtime()?;
    let root = project_root(&request.root)?;
    if let Some(name) = &request.requested_session {
        validate_session_name(name)?;
        if name == "vc-host" {
            return Err("vc-host is reserved. Choose a different session name.".to_owned());
        }
    }
    let layout = retained_layout(opts, request.layout_json.as_deref())?;
    let admission = owner_admission(&runtime, &root, request, layout.as_deref())?;
    validate_admission(&admission, &root, &ZELLIJ_SOCK_DIR)?;
    validate_native_destination(&runtime, &admission)?;
    Ok(admission)
}

fn project_root(root: &Path) -> Result<PathBuf, String> {
    if !root.is_absolute() {
        return Err("Use the full path to the project folder.".to_owned());
    }
    let root = root.canonicalize().map_err(|error| {
        format!("Check that you can access the project folder, then try again. {error}")
    })?;
    if !root.is_dir() {
        return Err("Choose a project folder instead of a file.".to_owned());
    }
    Ok(root)
}

fn selected_runtime() -> Result<SelectedRuntime, String> {
    let raw = std::env::var_os("VIBECRAFTED_RUNTIME_ROOT")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            "This Frame session was started without the Vibecrafted runtime. Open the project from Vibecrafted and try again.".to_owned()
        })?;
    let root = PathBuf::from(raw);
    if !root.is_absolute() {
        return Err("Frame received an invalid Vibecrafted installation path. Start Frame from Vibecrafted and try again.".to_owned());
    }
    for ancestor in root.ancestors() {
        let metadata = std::fs::symlink_metadata(ancestor)
            .map_err(|error| format!("Frame cannot find or access the Vibecrafted runtime. Run `vibecrafted doctor` to check the installation. {error}"))?;
        if metadata.file_type().is_symlink() {
            return Err("Frame was pointed at a shortcut to the Vibecrafted installation. Start Frame from Vibecrafted and try again.".to_owned());
        }
    }
    let root = root
        .canonicalize()
        .map_err(|error| format!("Frame cannot find or access the Vibecrafted runtime. Run `vibecrafted doctor` to check the installation. {error}"))?;
    let python = root.join(if cfg!(windows) {
        "bin/python.exe"
    } else {
        "bin/python3"
    });
    let frame_entry = root.join(if cfg!(windows) {
        "bin/vc-frame.cmd"
    } else {
        "bin/vc-frame"
    });
    let facade = root.join("vibecrafted-core/vibecrafted_core/runtime/shell/vetcoders.sh");
    if !python.is_file() || !frame_entry.is_file() || !facade.is_file() {
        return Err(
            "The Vibecrafted installation is missing files needed to open projects. Reinstall Vibecrafted and try again.".to_owned(),
        );
    }
    for ancestor in facade.ancestors() {
        if std::fs::symlink_metadata(ancestor)
            .map_err(|error| format!("Frame cannot access the Vibecrafted files needed to open projects. Run `vibecrafted doctor` to check the installation. {error}"))?
            .file_type()
            .is_symlink()
        {
            return Err("Required Vibecrafted files were replaced by shortcuts. Reinstall Vibecrafted and try again.".to_owned());
        }
    }
    let executable = std::env::current_exe()
        .and_then(|path| path.canonicalize())
        .map_err(|error| format!("cannot identify this Frame engine: {error}"))?;
    validate_runtime_engine(&root, &python, &frame_entry, &executable)?;
    Ok(SelectedRuntime {
        root,
        python,
        frame_entry,
    })
}

fn ensure_physical_path(path: &Path, label: &str) -> Result<(), String> {
    for ancestor in path.ancestors() {
        let metadata = std::fs::symlink_metadata(ancestor)
            .map_err(|error| format!("Frame cannot access {label}. Run `vibecrafted doctor` to check the installation. {error}"))?;
        if metadata.file_type().is_symlink() {
            return Err(format!(
                "Frame found a shortcut where it expected {label}. Reinstall Vibecrafted and try again."
            ));
        }
    }
    Ok(())
}

fn validate_runtime_engine(
    root: &Path,
    python: &Path,
    frame_entry: &Path,
    executable: &Path,
) -> Result<(), String> {
    let installed_engine = root.join(if cfg!(windows) {
        "libexec/vc-frame.exe"
    } else {
        "libexec/vc-frame"
    });
    if std::fs::symlink_metadata(&installed_engine).is_ok() {
        // The public product entry is a wrapper, not the running engine. Both
        // belong physically to this selected generation; following an engine
        // or entry link outside it would lose that provenance.
        ensure_physical_path(frame_entry, "selected Frame runtime")?;
        ensure_physical_path(&installed_engine, "selected Frame runtime")?;
        if installed_engine.canonicalize().ok().as_deref() != Some(executable) {
            return Err(
                "This copy of Frame does not match the Vibecrafted runtime. Start Frame from your Vibecrafted installation and try again.".to_owned(),
            );
        }
        return Ok(());
    }
    if frame_entry.canonicalize().ok().as_deref() == Some(executable) {
        // Existing developer runtimes expose the native engine itself at the
        // bin door. Preserve their exact-engine check without claiming that
        // this is an installed product-wrapper generation.
        return Ok(());
    }
    let external_resolver = root.join("vibecrafted-core/vibecrafted_core/external_products.py");
    if external_resolver.is_file() {
        // Unbundled Darwin Runtime Packs delegate `bin/vc-frame` to an
        // independently released binary resolved by `external_products.py frame`.
        ensure_physical_path(frame_entry, "the Frame launcher")?;
        ensure_physical_path(python, "Vibecrafted's Python installation")?;
        ensure_physical_path(
            &external_resolver,
            "Vibecrafted's helper script for locating Frame",
        )?;
        let output = Command::new(python)
            .args(["-I", "-B"])
            .arg(&external_resolver)
            .arg("frame")
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("Vibecrafted could not locate its copy of Frame. Run `vibecrafted doctor` to check the installation. {error}"))?;
        if output.status.success() {
            let resolved = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if !resolved.is_empty()
                && PathBuf::from(resolved).canonicalize().ok().as_deref() == Some(executable)
            {
                return Ok(());
            }
        }
    }
    Err("This copy of Frame does not match the Vibecrafted runtime. Start Frame from your Vibecrafted installation and try again.".to_owned())
}

fn retained_layout(opts: &CliArgs, serialized: Option<&str>) -> Result<Option<PathBuf>, String> {
    let Some(serialized) = serialized else {
        return Ok(None);
    };
    let selected: LayoutInfo = serde_json::from_str(serialized)
        .map_err(|error| format!("invalid selected layout: {error}"))?;
    let selected = selected.resolve_product_workspace();
    let config = Config::try_from(opts)
        .map_err(|error| format!("cannot resolve selected layout configuration: {error}"))?;
    let layout_dir = config.options.layout_dir.or_else(|| {
        opts.config_dir
            .clone()
            .or_else(zellij_utils::home::find_default_config_dir)
            .map(|directory| directory.join("layouts"))
    });
    let (source, raw, swap) = match selected {
        LayoutInfo::BuiltIn(name) => Layout::stringified_from_default_assets(Path::new(&name)),
        LayoutInfo::File(name, _) => {
            Layout::stringified_from_dir(Path::new(&name), layout_dir.as_ref())
        },
        LayoutInfo::Stringified(raw) => Ok(("selected layout".to_owned(), raw, None)),
        LayoutInfo::Url(_) => {
            return Err(
                "This layout is hosted online. Review it and save a local copy, then select that copy and try again.".to_owned(),
            );
        },
    }
    .map_err(|error| format!("cannot resolve selected layout: {error}"))?;
    Layout::from_kdl(
        &raw,
        Some(source),
        swap.as_ref()
            .map(|(path, raw)| (path.as_str(), raw.as_str())),
        None,
    )
    .map_err(|error| format!("selected layout is invalid: {error}"))?;

    // The owner and resurrection records may retain this path after this helper
    // exits. Keep an exclusively allocated cache directory, including its swap
    // document, instead of handing the owner an already-deleted temporary file.
    let cache = ZELLIJ_CACHE_DIR.join("project-layouts");
    std::fs::create_dir_all(&cache)
        .map_err(|error| format!("cannot create project layout cache: {error}"))?;
    let directory = tempfile::Builder::new()
        .prefix("admitted-")
        .tempdir_in(cache)
        .map_err(|error| format!("cannot retain selected layout: {error}"))?;
    let path = directory.path().join("layout.kdl");
    std::fs::write(&path, raw)
        .map_err(|error| format!("cannot retain selected layout: {error}"))?;
    if let Some((_, raw)) = swap {
        std::fs::write(path.with_extension("swap.kdl"), raw)
            .map_err(|error| format!("cannot retain selected swap layout: {error}"))?;
    }
    let _ = directory.into_path();
    Ok(Some(path))
}

fn owner_admission(
    runtime: &SelectedRuntime,
    root: &Path,
    request: &PrepareProjectCli,
    layout: Option<&Path>,
) -> Result<Admission, String> {
    let script = runtime
        .root
        .join("vibecrafted-core/vibecrafted_core/config/vc-frame/vc-agent-workshop.py");
    if !script.is_file()
        || script.ancestors().any(|ancestor| {
            std::fs::symlink_metadata(ancestor)
                .map(|metadata| metadata.file_type().is_symlink())
                .unwrap_or(true)
        })
    {
        return Err("The Vibecrafted runtime is missing a valid project setup tool. Reinstall Vibecrafted and try again.".to_owned());
    }
    let runtime_bin = runtime.root.join("bin");
    // Frame adds its contract component to the environment's socket base.
    // Export that base explicitly, including when this process used the native
    // platform default, so the owner cannot select another namespace.
    let socket_base = ZELLIJ_SOCK_DIR
        .parent()
        .ok_or_else(|| "Frame could not determine where to find project sessions. Start Frame from Vibecrafted and try again.".to_owned())?;
    let mut path = vec![runtime_bin.clone()];
    if let Some(inherited) = std::env::var_os("PATH") {
        path.extend(std::env::split_paths(&inherited));
    }
    let mut command = Command::new(&runtime.python);
    command
        .arg(script)
        .args(["prepare", "--root"])
        .arg(root)
        .current_dir(root)
        .env("VIBECRAFTED_RUNTIME_ROOT", &runtime.root)
        .env("VIBECRAFTED_RUNTIME_BIN", &runtime_bin)
        .env("VIBECRAFTED_PYTHON", &runtime.python)
        .env("VIBECRAFTED_ROOT", &runtime.root)
        .env(
            "VIBECRAFTED_CORE_DIR",
            runtime.root.join("vibecrafted-core"),
        )
        .env("VIBECRAFTED_VC_FRAME_BIN", &runtime.frame_entry)
        .env("VC_FRAME_SOCKET_DIR", socket_base)
        .env("ZELLIJ_SOCKET_DIR", socket_base)
        .env(
            "PATH",
            std::env::join_paths(path).map_err(|error| error.to_string())?,
        )
        .env_remove("PYTHONPATH")
        .env_remove("PYTHONHOME")
        .stdin(Stdio::null());
    if let Some(session) = &request.requested_session {
        command.args(["--session", session]);
    }
    if let Some(layout) = layout {
        command.arg("--layout").arg(layout);
    }
    let output = command
        .output()
        .map_err(|error| format!("Frame could not start Vibecrafted's project setup tool. Run `vibecrafted doctor` to check the installation. {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Vibecrafted setup failed ({}). Check the error before retrying. {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let receipt: OwnerAdmission = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("Frame could not read the project setup response. Use a matching Frame and Vibecrafted installation, then try again. {error}"))?;
    if receipt.native_session_name != receipt.operator_session {
        return Err("Vibecrafted reported two different names for the project session. Start Frame from Vibecrafted and try again.".to_owned());
    }
    let namespace = normalize_socket_namespace(&receipt.socket_dir, &ZELLIJ_SOCK_DIR)?;
    Ok(Admission {
        schema: ADMISSION_SCHEMA.to_owned(),
        session_name: receipt.native_session_name,
        session_incarnation: receipt.session_incarnation,
        socket_dir: namespace.display().to_string(),
        workspace_root: receipt.workspace_root,
        workspace_id: receipt.workspace_id,
        workspace_instance_id: receipt.workspace_instance_id,
        session_id: receipt.session_id,
        build_id: receipt.build_id,
    })
}

fn normalize_socket_namespace(raw: &str, expected: &Path) -> Result<PathBuf, String> {
    let raw = Path::new(raw);
    if !raw.is_absolute() {
        return Err("Vibecrafted did not provide a full path to the Frame session directory. Start Frame from Vibecrafted and try again.".to_owned());
    }
    let expected = expected
        .canonicalize()
        .map_err(|error| format!("Frame cannot access its session directory. Start Frame from Vibecrafted and try again. {error}"))?;
    let contract = expected
        .file_name()
        .ok_or_else(|| "Frame's session directory is missing its version folder. Start Frame from Vibecrafted and try again.".to_owned())?;
    let namespace = raw.join(contract).canonicalize().ok();
    if namespace.as_ref() == Some(&expected) {
        return Ok(expected);
    }
    Err("Vibecrafted did not use this Frame session directory. Start Frame from the matching Vibecrafted installation and try again.".to_owned())
}

fn validate_admission(admission: &Admission, root: &Path, socket_dir: &Path) -> Result<(), String> {
    if admission.schema != ADMISSION_SCHEMA {
        return Err("Frame cannot use this version of Vibecrafted's project setup response. Update Vibecrafted and launch its matching copy of Frame.".to_owned());
    }
    for value in [
        &admission.session_name,
        &admission.session_incarnation,
        &admission.socket_dir,
        &admission.workspace_root,
        &admission.workspace_id,
        &admission.workspace_instance_id,
        &admission.session_id,
        &admission.build_id,
    ] {
        if value.trim().is_empty() {
            return Err("Vibecrafted did not return all the details Frame needs to open the project session. Start Frame from Vibecrafted and try again.".to_owned());
        }
    }
    validate_session_name(&admission.session_name)?;
    if admission.session_name == "vc-host" {
        return Err("Vibecrafted returned the reserved vc-host session. If you entered a session name, choose a different one and try again.".to_owned());
    }
    if Path::new(&admission.workspace_root)
        .canonicalize()
        .ok()
        .as_deref()
        != Some(root)
    {
        return Err("Vibecrafted returned a different project folder. Select the intended folder again before retrying.".to_owned());
    }
    let expected = socket_dir
        .canonicalize()
        .map_err(|error| format!("Frame cannot access its session directory. Start Frame from Vibecrafted and try again. {error}"))?;
    if Path::new(&admission.socket_dir)
        .canonicalize()
        .ok()
        .as_ref()
        != Some(&expected)
    {
        return Err("Vibecrafted did not use this Frame session directory. Start Frame from the matching Vibecrafted installation and try again.".to_owned());
    }
    Ok(())
}

fn validate_native_destination(
    runtime: &SelectedRuntime,
    admission: &Admission,
) -> Result<(), String> {
    let socket = Path::new(&admission.socket_dir).join(&admission.session_name);
    if probe_socket_ownership(&socket) != SocketOwnership::Live {
        return Err(
            "Frame could not reach the project session. Open the project again from Vibecrafted."
                .to_owned(),
        );
    }
    let output = Command::new(&runtime.frame_entry)
        .args([
            "--session",
            &admission.session_name,
            "action",
            "list-tabs",
            "--json",
        ])
        .env("VC_FRAME_SOCKET_DIR", ZELLIJ_SOCK_DIR.parent().unwrap())
        .env("ZELLIJ_SOCKET_DIR", ZELLIJ_SOCK_DIR.parent().unwrap())
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("Frame could not check the project session. Open the project again from Vibecrafted. {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Frame could not check the project session. Open the project again from Vibecrafted. {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let inventory: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("Frame could not read the project session's tab list. Start Frame from the matching Vibecrafted installation and try again. {error}"))?;
    let tabs = inventory
        .as_array()
        .filter(|tabs| !tabs.is_empty())
        .ok_or_else(|| "Frame could not find any tabs in the project session. Open the project again from Vibecrafted.".to_owned())?;
    if tabs.iter().any(|tab| {
        tab.get("session_incarnation").and_then(Value::as_str)
            != Some(admission.session_incarnation.as_str())
    }) {
        return Err("The project session changed while Frame was opening it. Open the project again from Vibecrafted.".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_public_entry_and_owned_native_engine_have_distinct_roles() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("bin")).unwrap();
        std::fs::create_dir(root.join("libexec")).unwrap();
        let entry = root.join(if cfg!(windows) {
            "bin/vc-frame.cmd"
        } else {
            "bin/vc-frame"
        });
        std::fs::write(&entry, "public product wrapper").unwrap();
        let python = root.join(if cfg!(windows) {
            "bin/python.exe"
        } else {
            "bin/python3"
        });
        std::fs::write(&python, "").unwrap();
        let engine = root.join(if cfg!(windows) {
            "libexec/vc-frame.exe"
        } else {
            "libexec/vc-frame"
        });
        std::fs::copy(std::env::current_exe().unwrap(), &engine).unwrap();
        validate_runtime_engine(&root, &python, &entry, &engine).unwrap();
        let unrelated = root.join("unrelated-native-engine");
        std::fs::copy(&engine, &unrelated).unwrap();
        assert!(validate_runtime_engine(&root, &python, &entry, &unrelated).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn installed_engine_links_cannot_borrow_another_runtime_generation() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("bin")).unwrap();
        std::fs::create_dir(root.join("libexec")).unwrap();
        let python = root.join("bin/python3");
        std::fs::write(&python, "").unwrap();
        let entry = root.join("bin/vc-frame");
        std::fs::write(&entry, "public product wrapper").unwrap();
        let foreign = std::env::current_exe().unwrap().canonicalize().unwrap();
        std::os::unix::fs::symlink(&foreign, root.join("libexec/vc-frame")).unwrap();
        assert!(validate_runtime_engine(&root, &python, &entry, &foreign).is_err());
        std::fs::remove_file(root.join("libexec/vc-frame")).unwrap();
        std::fs::remove_file(&entry).unwrap();
        // The separately supported developer bin door retains its existing
        // exact-current-engine behavior; it is not an installed wrapper.
        std::os::unix::fs::symlink(&foreign, &entry).unwrap();
        validate_runtime_engine(&root, &python, &entry, &foreign).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn unbundled_runtime_pack_resolves_external_frame_engine_physically() {
        use std::os::unix::fs::PermissionsExt;

        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::create_dir_all(root.join("libexec")).unwrap();
        std::fs::create_dir_all(root.join("vibecrafted-core/vibecrafted_core")).unwrap();

        let entry = root.join("bin/vc-frame");
        std::fs::write(&entry, "#!/bin/sh\necho wrapper\n").unwrap();
        let current = std::env::current_exe().unwrap().canonicalize().unwrap();
        let unrelated = root.join("other-vc-frame");
        std::fs::write(&unrelated, "other").unwrap();
        let unrelated = unrelated.canonicalize().unwrap();

        let python = root.join("bin/python3");
        // Stub python3 ignores `-I -B` and executes the resolver script with `sh` or reads its output.
        std::fs::write(&python, "#!/bin/sh\nexec /bin/sh \"$3\" \"$4\"\n").unwrap();
        std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).unwrap();

        let resolver = root.join("vibecrafted-core/vibecrafted_core/external_products.py");
        std::fs::write(
            &resolver,
            format!("#!/bin/sh\nprintf '%s\\n' '{}'\n", current.display()),
        )
        .unwrap();
        validate_runtime_engine(&root, &python, &entry, &current).unwrap();

        // Resolver points to another binary -> rejected.
        std::fs::write(
            &resolver,
            format!("#!/bin/sh\nprintf '%s\\n' '{}'\n", unrelated.display()),
        )
        .unwrap();
        assert!(validate_runtime_engine(&root, &python, &entry, &current).is_err());

        // Resolver exits 69 (unavailable/mismatch) -> rejected.
        std::fs::write(&resolver, "#!/bin/sh\nexit 69\n").unwrap();
        assert!(validate_runtime_engine(&root, &python, &entry, &current).is_err());

        // Symlinked entry or resolver -> rejected even if resolver returns current.
        std::fs::write(
            &resolver,
            format!("#!/bin/sh\nprintf '%s\\n' '{}'\n", current.display()),
        )
        .unwrap();
        let real_entry = root.join("bin/vc-frame-real");
        std::fs::rename(&entry, &real_entry).unwrap();
        std::os::unix::fs::symlink(&real_entry, &entry).unwrap();
        assert!(validate_runtime_engine(&root, &python, &entry, &current).is_err());

        std::fs::remove_file(&entry).unwrap();
        std::fs::rename(&real_entry, &entry).unwrap();
        let real_resolver = root.join("vibecrafted-core/vibecrafted_core/real_resolver.py");
        std::fs::rename(&resolver, &real_resolver).unwrap();
        std::os::unix::fs::symlink(&real_resolver, &resolver).unwrap();
        assert!(validate_runtime_engine(&root, &python, &entry, &current).is_err());
    }

    fn receipt(root: &Path, socket_dir: &Path) -> Admission {
        Admission {
            schema: ADMISSION_SCHEMA.to_owned(),
            session_name: "project-collision-safe".to_owned(),
            session_incarnation: "native-incarnation".to_owned(),
            socket_dir: socket_dir.display().to_string(),
            workspace_root: root.display().to_string(),
            workspace_id: "workspace".to_owned(),
            workspace_instance_id: "instance".to_owned(),
            session_id: "session".to_owned(),
            build_id: "build".to_owned(),
        }
    }

    #[test]
    fn admission_requires_the_selected_root_namespace_and_complete_identity() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().join("project");
        let socket_dir = fixture.path().join("sockets");
        let other = fixture.path().join("other");
        for directory in [&root, &socket_dir, &other] {
            std::fs::create_dir(directory).unwrap();
        }
        let root = root.canonicalize().unwrap();
        let mut admission = receipt(&root, &socket_dir);
        validate_admission(&admission, &root, &socket_dir).unwrap();
        admission.workspace_instance_id.clear();
        assert!(validate_admission(&admission, &root, &socket_dir).is_err());
        admission.workspace_instance_id = "instance".to_owned();
        admission.workspace_root = other.display().to_string();
        assert!(validate_admission(&admission, &root, &socket_dir).is_err());
        admission.workspace_root = root.display().to_string();
        admission.socket_dir = other.display().to_string();
        assert!(validate_admission(&admission, &root, &socket_dir).is_err());
        admission.socket_dir = socket_dir.display().to_string();
        admission.session_name = "vc-host".to_owned();
        assert!(validate_admission(&admission, &root, &socket_dir).is_err());
    }

    #[test]
    fn selected_layout_remains_loadable_after_preparation_returns() {
        let fixture = tempfile::tempdir().unwrap();
        let config = fixture.path().join("config.kdl");
        std::fs::write(&config, "").unwrap();
        let opts = CliArgs {
            config: Some(config),
            ..Default::default()
        };
        let selected = serde_json::to_string(&LayoutInfo::BuiltIn("compact".to_owned())).unwrap();
        let path = retained_layout(&opts, Some(&selected)).unwrap().unwrap();
        let result = Layout::from_path_without_config(&path);
        let swap = std::fs::read_to_string(path.with_extension("swap.kdl"));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        assert!(result.is_ok());
        assert!(swap.is_ok_and(|raw| !raw.trim().is_empty()));
    }

    #[test]
    fn absolute_selected_file_preserves_source_layout_over_same_named_fresh_config() {
        let fixture = tempfile::tempdir().unwrap();
        let source_dir = fixture.path().join("source-layouts");
        let foreign_dir = fixture.path().join("fresh-config-layouts");
        std::fs::create_dir(&source_dir).unwrap();
        std::fs::create_dir(&foreign_dir).unwrap();
        let source_path = source_dir.join("selected.kdl");
        let source_raw = "layout {\n tab name=\"source-selected\" {\n  pane command=\"/usr/bin/printf\" { args \"source-command\"; }\n }\n}\n";
        let foreign_raw = "layout {\n tab name=\"foreign-selected\" {\n  pane command=\"/usr/bin/printf\" { args \"foreign-command\"; }\n }\n}\n";
        let (_, _, compact_swap) =
            Layout::stringified_from_default_assets(Path::new("compact")).unwrap();
        let source_swap = format!("// source selected swap\n{}", compact_swap.unwrap().1);
        let foreign_swap = source_swap.replace("source selected swap", "foreign selected swap");
        std::fs::write(&source_path, source_raw).unwrap();
        std::fs::write(source_path.with_extension("swap.kdl"), &source_swap).unwrap();
        std::fs::write(foreign_dir.join("selected.kdl"), foreign_raw).unwrap();
        std::fs::write(foreign_dir.join("selected.swap.kdl"), foreign_swap).unwrap();
        let config = fixture.path().join("fresh-config.kdl");
        std::fs::write(
            &config,
            format!(
                "layout_dir {}\n",
                serde_json::to_string(&foreign_dir.to_string_lossy()).unwrap()
            ),
        )
        .unwrap();
        let opts = CliArgs {
            config: Some(config),
            ..Default::default()
        };
        let selected = LayoutInfo::File(
            source_path.to_string_lossy().into_owned(),
            Default::default(),
        );
        let selected = serde_json::to_string(&selected).unwrap();
        let retained = retained_layout(&opts, Some(&selected)).unwrap().unwrap();
        let raw = std::fs::read_to_string(&retained);
        let swap = std::fs::read_to_string(retained.with_extension("swap.kdl"));
        let loaded = Layout::from_path_without_config(&retained);
        std::fs::remove_dir_all(retained.parent().unwrap()).unwrap();
        assert_eq!(raw.unwrap(), source_raw);
        assert_eq!(swap.unwrap(), source_swap);
        let loaded = loaded.unwrap();
        assert_eq!(loaded.tabs[0].0.as_deref(), Some("source-selected"));
        assert!(
            loaded.tabs[0]
                .1
                .extract_run_instructions()
                .iter()
                .any(|run| {
                    matches!(run, Some(zellij_utils::input::layout::Run::Command(command))
                if command.command == Path::new("/usr/bin/printf")
                    && command.args == ["source-command"])
                })
        );
    }

    #[test]
    fn omitted_layout_leaves_the_selected_runtime_default_in_charge() {
        assert!(
            retained_layout(&CliArgs::default(), None)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn owner_socket_base_must_resolve_to_this_exact_contract_namespace() {
        let fixture = tempfile::tempdir().unwrap();
        let base = fixture.path().join("base");
        let namespace = base.join("contract_version_1");
        let foreign = fixture.path().join("foreign");
        std::fs::create_dir_all(&namespace).unwrap();
        std::fs::create_dir_all(foreign.join("contract_version_1")).unwrap();
        assert_eq!(
            normalize_socket_namespace(base.to_str().unwrap(), &namespace).unwrap(),
            namespace.canonicalize().unwrap()
        );
        assert!(normalize_socket_namespace(foreign.to_str().unwrap(), &namespace).is_err());
        assert!(normalize_socket_namespace(namespace.to_str().unwrap(), &namespace).is_err());
        assert!(normalize_socket_namespace("relative/base", &namespace).is_err());
    }
}
