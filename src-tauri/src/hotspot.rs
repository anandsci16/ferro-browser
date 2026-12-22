//! The Windows "Mobile hotspot" on this PC, so a phone can reach Ferro (LocalSend) without
//! any other network or internet. Uses the built-in Windows tethering API through
//! Windows PowerShell (always present on Windows 10/11), in a hidden window.

use serde::Serialize;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HotspotInfo {
    /// "on", "off", "starting" or "unknown"
    pub state: String,
    pub ssid: String,
    pub passphrase: String,
    pub clients: u32,
    /// which connection Windows says it shares (just information)
    pub shared: String,
    pub error: String,
    /// QR code (SVG) the iPhone camera can scan to join the hotspot
    pub qr_svg: String,
}

const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$out = @{ state = 'unknown'; ssid = ''; passphrase = ''; clients = 0; shared = ''; error = '' }
try {
  Add-Type -AssemblyName System.Runtime.WindowsRuntime
  $asTask = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' })[0]
  function Await($op, $type) { $t = $asTask.MakeGenericMethod($type).Invoke($null, @($op)); $t.Wait(-1) | Out-Null; $t.Result }
  $NI = [Windows.Networking.Connectivity.NetworkInformation, Windows.Networking.Connectivity, ContentType = WindowsRuntime]
  $TM = [Windows.Networking.NetworkOperators.NetworkOperatorTetheringManager, Windows.Networking.NetworkOperators, ContentType = WindowsRuntime]
  $RES = [Windows.Networking.NetworkOperators.NetworkOperatorTetheringOperationResult, Windows.Networking.NetworkOperators, ContentType = WindowsRuntime]
  # Windows needs "a connection to share": internet if any, otherwise the LAN, otherwise anything
  $p = $NI::GetInternetConnectionProfile()
  if (-not $p) { $p = @($NI::GetConnectionProfiles()) | Where-Object { -not $_.IsWlanConnectionProfile -and $_.GetNetworkConnectivityLevel() -ne 0 } | Select-Object -First 1 }
  if (-not $p) { $p = @($NI::GetConnectionProfiles()) | Where-Object { $_.GetNetworkConnectivityLevel() -ne 0 } | Select-Object -First 1 }
  if (-not $p) { throw 'Windows needs some network connection (e.g. the LAN cable) before it allows a hotspot.' }
  $out.shared = $p.ProfileName
  $tm = $TM::CreateFromConnectionProfile($p)
  $action = '__ACTION__'
  if ($action -eq 'start' -and $tm.TetheringOperationalState -ne 1) {
    $r = Await ($tm.StartTetheringAsync()) ($RES)
    if ([int]$r.Status -ne 0) { $out.error = ('' + $r.Status + ' ' + $r.AdditionalErrorMessage).Trim() }
  } elseif ($action -eq 'stop' -and $tm.TetheringOperationalState -eq 1) {
    $r = Await ($tm.StopTetheringAsync()) ($RES)
    if ([int]$r.Status -ne 0) { $out.error = ('' + $r.Status + ' ' + $r.AdditionalErrorMessage).Trim() }
  }
  $out.state = @('unknown', 'on', 'off', 'starting')[[int]$tm.TetheringOperationalState]
  $out.clients = [int]$tm.ClientCount
  $c = $tm.GetCurrentAccessPointConfiguration()
  $out.ssid = $c.Ssid
  $out.passphrase = $c.Passphrase
} catch {
  $out.error = $_.Exception.Message
}
$out | ConvertTo-Json -Compress
"#;

fn friendly_error(e: &str) -> String {
    let l = e.to_ascii_lowercase();
    if l.contains("wifidevice") || l.contains("wi-fi device") {
        "Wi-Fi is switched off on this PC. Turn Wi-Fi on (taskbar → Wi-Fi) and try again.".into()
    } else if l.contains("operationinprogress") {
        "Windows is still switching the hotspot. Try again in a few seconds.".into()
    } else if l.contains("limitedconnectivity") {
        "Windows refused: the connection it would share has limited connectivity.".into()
    } else if l.contains("access") && l.contains("denied") {
        "Windows did not allow Ferro to start the hotspot (company policy?). Start it from Settings → Network → Mobile hotspot.".into()
    } else {
        e.to_string()
    }
}

/// Join-this-Wi-Fi QR code ("WIFI:" format understood by the iPhone camera).
fn wifi_qr(ssid: &str, pass: &str) -> String {
    if ssid.is_empty() {
        return String::new();
    }
    let esc = |s: &str| {
        s.chars()
            .flat_map(|c| {
                if matches!(c, '\\' | ';' | ',' | ':' | '"') {
                    vec!['\\', c]
                } else {
                    vec![c]
                }
            })
            .collect::<String>()
    };
    let text = format!("WIFI:T:WPA;S:{};P:{};;", esc(ssid), esc(pass));
    match qrcode::QrCode::new(text.as_bytes()) {
        Ok(code) => code
            .render::<qrcode::render::svg::Color>()
            .min_dimensions(180, 180)
            .quiet_zone(true)
            .build(),
        Err(_) => String::new(),
    }
}

/// action: "status", "start" or "stop". Blocking (runs PowerShell): call off the main thread.
pub fn run(action: &str) -> HotspotInfo {
    let mut info = run_ps(action);
    if !info.error.is_empty() {
        info.error = friendly_error(&info.error);
    }
    if info.state == "on" {
        info.qr_svg = wifi_qr(&info.ssid, &info.passphrase);
    }
    info
}

#[cfg(windows)]
fn run_ps(action: &str) -> HotspotInfo {
    use base64::Engine;
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let action = match action {
        "start" | "stop" => action,
        _ => "status",
    };
    let script = SCRIPT.replace("__ACTION__", action);
    let utf16: Vec<u8> = script
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let encoded = base64::engine::general_purpose::STANDARD.encode(utf16);
    let ps = std::env::var("SystemRoot")
        .map(|r| format!("{r}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"))
        .unwrap_or_else(|_| "powershell.exe".into());
    let out = std::process::Command::new(ps)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &encoded,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let out = match out {
        Ok(o) => o,
        Err(e) => {
            return HotspotInfo {
                state: "unknown".into(),
                error: format!("Could not run Windows PowerShell: {e}"),
                ..Default::default()
            }
        }
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().rev().find(|l| l.trim_start().starts_with('{'));
    let v: serde_json::Value = line
        .and_then(|l| serde_json::from_str(l).ok())
        .unwrap_or_default();
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let mut info = HotspotInfo {
        state: s("state"),
        ssid: s("ssid"),
        passphrase: s("passphrase"),
        clients: v["clients"].as_u64().unwrap_or(0) as u32,
        shared: s("shared"),
        error: s("error"),
        qr_svg: String::new(),
    };
    if info.state.is_empty() {
        info.state = "unknown".into();
        if info.error.is_empty() {
            let err = String::from_utf8_lossy(&out.stderr);
            info.error = err
                .lines()
                .next()
                .unwrap_or("No answer from Windows")
                .to_string();
        }
    }
    info
}

#[cfg(not(windows))]
fn run_ps(_action: &str) -> HotspotInfo {
    HotspotInfo {
        state: "unknown".into(),
        error: "The hotspot can only be started on Windows.".into(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qr() {
        let svg = wifi_qr("FERRO-ECR3", "pa;ss");
        assert!(svg.starts_with("<?xml") || svg.starts_with("<svg"));
    }
}
