param(
    [ValidateSet('arm64-v8a','x86_64','all')][string]$Abi='all',
    [string]$Sdk=$env:ANDROID_HOME
)
$ErrorActionPreference = 'Stop'
if (!$Sdk) { $Sdk = $env:ANDROID_SDK_ROOT }
if (!$Sdk) { $Sdk = Join-Path $env:LOCALAPPDATA 'Android\Sdk' }
$bin = Join-Path $Sdk 'ndk\28.1.13356709\toolchains\llvm\prebuilt\windows-x86_64\bin'
if (!(Test-Path "$bin\clang.exe")) { throw "NDK 28.1.13356709 requis dans $Sdk\ndk" }
$targets = [ordered]@{'x86_64'='x86_64-linux-android'; 'arm64-v8a'='aarch64-linux-android'}
Push-Location (Split-Path $PSScriptRoot -Parent)
try {
    foreach ($arch in $targets.Keys) {
        if ($Abi -ne 'all' -and $arch -ne $Abi) { continue }
        $triple = $targets[$arch]
        $slug = $triple.Replace('-','_')
        $target = 'CARGO_TARGET_' + $slug.ToUpperInvariant()
        $flags = "--target=$($triple)26"
        Set-Item "env:CC_$slug" "$bin\clang.exe"
        Set-Item "env:CXX_$slug" "$bin\clang++.exe"
        Set-Item "env:AR_$slug" "$bin\llvm-ar.exe"
        Set-Item "env:CFLAGS_$slug" $flags
        Set-Item "env:CXXFLAGS_$slug" $flags
        Set-Item "env:$($target)_LINKER" "$bin\clang.exe"
        # Conserver les chemins locaux du compilateur hors des APK publics.
        $env:CARGO_ENCODED_RUSTFLAGS = @("-Clink-arg=$flags", "-Clink-arg=-Wl,-z,max-page-size=16384",
            "--remap-path-prefix=$env:USERPROFILE=/build",
            "--remap-path-prefix=$($env:USERPROFILE.Replace('\','/'))=/build") -join [char]31
        cargo rustc --target $triple --release --locked --lib --crate-type cdylib --jobs 8
        if ($LASTEXITCODE) { throw "Echec de la compilation Rust pour $triple" }
        $dest = "$PSScriptRoot\native\$arch"
        New-Item -ItemType Directory -Force $dest | Out-Null
        $output = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
        Copy-Item -LiteralPath "$output\$triple\release\libfiliroh.so" -Destination $dest -Force
    }
} finally { Pop-Location }
