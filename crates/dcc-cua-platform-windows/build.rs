//! Precompile the built-in UIA helper once when targeting Windows from a
//! Windows host with an installed .NET SDK. No SDK or DLL is needed on the
//! target machine. Other build hosts retain the same Add-Type source path.

use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
};

fn main() {
    println!("cargo:rustc-check-cfg=cfg(uia_precompiled)");
    println!("cargo:rerun-if-changed=assets/windows_uia_native.cs");
    println!("cargo:rerun-if-changed=assets/windows_uia_background.cs");
    println!("cargo:rerun-if-env-changed=DCC_CUA_PRECOMPILE_UIA");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let setting = env::var("DCC_CUA_PRECOMPILE_UIA").unwrap_or_else(|_| "auto".into());
    match setting.as_str() {
        "off" => return,
        "auto" | "required" => {}
        _ => panic!("DCC_CUA_PRECOMPILE_UIA must be auto, required or off"),
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output path"));
    if cfg!(windows) && compile(&out) {
        println!("cargo:rustc-cfg=uia_precompiled");
    } else if setting == "required" {
        panic!("Building the Windows UIA helper requires the .NET SDK and .NET Framework 4");
    }
}

fn root(key: &str) -> Option<PathBuf> {
    println!("cargo:rerun-if-env-changed={key}");
    env::var_os(key)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

// Select a stable Roslyn explicitly. Never search the working directory or
// invoke a package restore. Use framework references shared by both PS hosts.
fn compiler(sdk: &Path) -> Option<PathBuf> {
    std::fs::read_dir(sdk)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let version = entry
                .file_name()
                .to_str()?
                .split('.')
                .map(str::parse::<u32>)
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            let file = entry.path().join("Roslyn/bincore/csc.dll");
            (version.len() == 3 && file.is_file()).then_some((version, file))
        })
        .max_by_key(|(version, _)| version.clone())
        .map(|(_, file)| file)
}

fn argument(prefix: &str, file: &Path) -> OsString {
    let mut result = OsString::from(prefix);
    result.push(file);
    result
}

fn compile(out: &Path) -> bool {
    let (Some(programs), Some(system)) = (root("ProgramFiles"), root("SystemRoot")) else {
        return false;
    };
    let runtime = programs.join("dotnet");
    let host = runtime.join("dotnet.exe");
    let Some(csc) = compiler(&runtime.join("sdk")) else {
        return false;
    };
    let framework = system.join("Microsoft.NET/Framework64/v4.0.30319");
    let mscorlib = framework.join("mscorlib.dll");
    let system_lib = framework.join("System.dll");
    if ![&host, &mscorlib, &system_lib]
        .iter()
        .all(|file| file.is_file())
    {
        return false;
    }
    println!("cargo:rerun-if-changed={}", csc.display());
    let mut compile = Command::new(host);
    compile.arg(csc);
    if let Some(types) = background_interop(out, &system) {
        compile
            .arg(argument("/link:", &types))
            .arg("assets/windows_uia_background.cs");
    }
    let status = compile
        .args([
            "/noconfig",
            "/nostdlib+",
            "/nologo",
            "/target:library",
            "/deterministic+",
            "/platform:anycpu",
            "/optimize+",
            "/debug-",
        ])
        .arg(argument("/reference:", &mscorlib))
        .arg(argument("/reference:", &system_lib))
        .arg(argument("/out:", &out.join("DccCuaUia.dll")))
        .arg("assets/windows_uia_native.cs")
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .status()
        .expect("run the installed .NET compiler");
    assert!(status.success(), "UIA helper compilation failed");
    true
}

// Embed only the SDK interface metadata actually used by the background
// helper. No generated interop assembly or SDK is loaded at runtime.
fn background_interop(out: &Path, system: &Path) -> Option<PathBuf> {
    let sdk = root("ProgramFiles(x86)")?.join("Microsoft SDKs/Windows/v10.0A/bin");
    let tool = ["NETFX 4.8.1 Tools", "NETFX 4.8 Tools"]
        .into_iter()
        .map(|dir| sdk.join(dir).join("x64/TlbImp.exe"))
        .find(|p| p.is_file())?;
    let input = system.join("System32/UIAutomationCore.dll");
    let target = out.join("DccUiaTypes.dll");
    println!("cargo:rerun-if-changed={}", input.display());
    let status = Command::new(tool)
        .arg(input)
        .arg(argument("/out:", &target))
        .args(["/namespace:DccUia", "/silent", "/machine:Agnostic"])
        .status()
        .ok()?;
    status.success().then_some(target)
}
