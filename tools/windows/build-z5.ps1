# Builds RustTube Z5: the exact compiler setup of the published discharge readings.
#
#   Rust 1.100.0 for x86_64-pc-windows-gnullvm · -C target-cpu=znver5 · no loop vectorization
#   opt-level 3 · ThinLTO · 8 codegen units · linked by clang (MSYS2 CLANG64) with LLVM lld
#   C/C++ dependencies: clang -march=znver5 -O3 -flto=thin -fno-vectorize
#
# Usage, from the repository root (Windows PowerShell 5.1 or 7):
#   .\tools\windows\build-z5.ps1            # portable code, Z5 flags
#   .\tools\windows\build-z5.ps1 -Local     # plus z5-local.patch (the author's exact build)
#
# Output: target\x86_64-pc-windows-gnullvm\release\rusttube.exe
# Put third_party\mpv\libmpv-2.dll (libmpv 0.42 or newer) next to it before running it.
[CmdletBinding()]
param(
    # LLVM 23 install with clang.exe, clang++.exe, llvm-ar.exe and ld.lld.exe in bin\
    [string]$LlvmDir = 'C:\llvm-install',
    # MSYS2 CLANG64 environment: its clang drives the link and provides the MinGW sysroot
    [string]$Clang64Dir = 'C:\msys64\clang64',
    [string]$Toolchain = '1.100.0-x86_64-pc-windows-gnullvm',
    [int]$Jobs = 12,
    # Also apply tools\windows\z5-local.patch for the duration of the build
    [switch]$Local
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$target = 'x86_64-pc-windows-gnullvm'

function Need($path, $what) {
    if (-not (Test-Path $path)) { throw "Missing $what at $path" }
}
Need "$LlvmDir\bin\clang.exe" 'LLVM clang'
Need "$LlvmDir\bin\ld.lld.exe" 'LLVM lld'
Need "$Clang64Dir\bin\clang.exe" 'MSYS2 CLANG64 clang'
$resource = Get-ChildItem "$Clang64Dir\lib\clang" -Directory | Sort-Object { [int]$_.Name } | Select-Object -Last 1
if (-not $resource) { throw "No clang resource directory in $Clang64Dir\lib\clang" }
$fxc = Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\bin\*\x64\fxc.exe' -ErrorAction SilentlyContinue |
    Sort-Object FullName | Select-Object -Last 1
if (-not $fxc) { throw 'fxc.exe not found: install the Windows SDK' }
if (-not (rustup toolchain list | Select-String -SimpleMatch $Toolchain)) {
    throw "Rust toolchain $Toolchain missing: rustup toolchain install $Toolchain --profile minimal"
}

$sl = { param($p) $p -replace '\\', '/' }
$env:RUSTUP_TOOLCHAIN = $Toolchain
$env:PATH = "$Clang64Dir\bin;$LlvmDir\bin;$env:PATH"
$env:CARGO_PROFILE_RELEASE_OPT_LEVEL = '3'
$env:CARGO_PROFILE_RELEASE_LTO = 'thin'
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '8'
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER = "$Clang64Dir\bin\clang.exe"
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_RUSTFLAGS =
    "-Ctarget-cpu=znver5 -Cno-vectorize-loops -Clink-arg=--ld-path=$(& $sl "$LlvmDir\bin\ld.lld.exe")"
$env:CC = "$LlvmDir\bin\clang.exe"
$env:CXX = "$LlvmDir\bin\clang++.exe"
$env:AR = "$LlvmDir\bin\llvm-ar.exe"
$env:CFLAGS = "--target=x86_64-w64-windows-gnu --sysroot=$(& $sl $Clang64Dir) " +
    "-resource-dir=$(& $sl $resource.FullName) -march=znver5 -O3 -flto=thin -fno-vectorize"
$env:CXXFLAGS = $env:CFLAGS
$env:GPUI_FXC_PATH = $fxc.FullName

Push-Location $repo
$patched = $false
try {
    # rquickjs-sys 0.14.0 ships no bindings for gnullvm and passes MSVC-only CFLAGS
    # on Windows: build a patched copy (the GNU bindings match this target's ABI).
    cargo fetch --locked --target $target
    if ($LASTEXITCODE) { throw 'cargo fetch failed' }
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
    $qjsSrc = Get-ChildItem "$cargoHome\registry\src\*\rquickjs-sys-0.14.0" -Directory | Select-Object -First 1
    if (-not $qjsSrc) { throw 'rquickjs-sys 0.14.0 not found in the cargo registry' }
    $qjs = "$repo\target\z5\rquickjs-sys"
    if (Test-Path $qjs) { Remove-Item $qjs -Recurse -Force }
    New-Item -ItemType Directory -Force (Split-Path $qjs) | Out-Null
    Copy-Item $qjsSrc.FullName $qjs -Recurse
    Copy-Item "$qjs\src\bindings\x86_64-pc-windows-gnu.rs" "$qjs\src\bindings\$target.rs"
    $build = Get-Content "$qjs\build.rs" -Raw
    $old = 'env::set_var("CFLAGS", "-DWIN32_LEAN_AND_MEAN -std=c11");'
    if (-not $build.Contains($old)) { throw 'rquickjs-sys build.rs changed: update this script' }
    [IO.File]::WriteAllText("$qjs\build.rs",
        $build.Replace($old, 'builder.define("WIN32_LEAN_AND_MEAN", None).flag("-std=c11");'))

    if ($Local) {
        git apply tools/windows/z5-local.patch
        if ($LASTEXITCODE) { throw 'z5-local.patch does not apply' }
        $patched = $true
    }
    cargo build --release --target $target --bin rusttube -j $Jobs `
        --config "patch.crates-io.rquickjs-sys.path='$(& $sl $qjs)'"
    if ($LASTEXITCODE) { throw 'cargo build failed' }
    $exe = "$repo\target\$target\release\rusttube.exe"
    Write-Host "Built $exe"
    Write-Host ('SHA-256 ' + (Get-FileHash $exe -Algorithm SHA256).Hash)
}
finally {
    if ($patched) { git apply -R tools/windows/z5-local.patch }
    # the patched rquickjs-sys is recorded in Cargo.lock during the build only
    git checkout -- Cargo.lock
    Pop-Location
}
