[CmdletBinding()]
param(
    [string]$Configuration = "Release",
    [string]$TargetTriple = "x86_64-pc-windows-msvc",
    [string]$TargetDirectory = "",
    [string]$OutputDirectory = "artifacts",
    [string]$Version = "",
    [string]$PfxPath = "",
    [string]$PfxPassword = "",
    [string]$SdkRoot = "",
    [switch]$Unsigned,
    [string]$PackageName = "",
    [string]$Publisher = "",
    [string]$PublisherDisplayName = "",
    [string]$DisplayName = "",
    [string]$OutputFileName = ""
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($Version)) {
    $workspaceManifest = Get-Content (Join-Path $root "Cargo.toml") -Raw
    $versionMatch = [regex]::Match($workspaceManifest, '(?m)^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"')
    if (-not $versionMatch.Success) {
        throw "Unable to determine package version from Cargo.toml"
    }
    $versionParts = $versionMatch.Groups[1].Value.Split('.')
    $Version = "{0}.{1}.{2}.0" -f $versionParts[0], $versionParts[1], $versionParts[2]
}
if ([string]::IsNullOrWhiteSpace($TargetDirectory)) {
    $TargetDirectory = Join-Path $root "target"
}
if (-not [System.IO.Path]::IsPathRooted($OutputDirectory)) {
    $OutputDirectory = Join-Path $root $OutputDirectory
}

$releaseDirectory = Join-Path $TargetDirectory (Join-Path $TargetTriple $Configuration)
$executable = Join-Path $releaseDirectory "stremio-winui.exe"
$bootstrap = Join-Path $releaseDirectory "Microsoft.WindowsAppRuntime.Bootstrap.dll"
if (-not (Test-Path $executable)) {
    throw "Required release file not found: $executable"
}
if (-not $Unsigned -and -not (Test-Path $bootstrap)) {
    throw "Required release file not found: $bootstrap"
}

$staging = Join-Path $OutputDirectory "staging"
$assets = Join-Path $staging "Assets"
if (Test-Path $staging) {
    Remove-Item -Recurse -Force $staging
}
New-Item -ItemType Directory -Force -Path $assets | Out-Null
Copy-Item $executable $staging
if (-not $Unsigned) {
    Copy-Item $bootstrap $staging
}
$libmpv = Join-Path $releaseDirectory "libmpv-2.dll"
if (Test-Path $libmpv) {
    Copy-Item $libmpv $staging
}
$licenseFile = Join-Path $root "LICENSE"
if (Test-Path $licenseFile) {
    Copy-Item $licenseFile $staging
}
Copy-Item (Join-Path $PSScriptRoot "assets\*") $assets -Recurse

$manifestDocument = [xml](Get-Content (Join-Path $PSScriptRoot "AppxManifest.xml") -Raw)
$manifestDocument.Package.Identity.Version = $Version
if (-not [string]::IsNullOrWhiteSpace($PackageName)) {
    $manifestDocument.Package.Identity.Name = $PackageName
}
if (-not [string]::IsNullOrWhiteSpace($Publisher)) {
    $manifestDocument.Package.Identity.Publisher = $Publisher
}
if (-not [string]::IsNullOrWhiteSpace($PublisherDisplayName)) {
    $manifestDocument.Package.Properties.PublisherDisplayName = $PublisherDisplayName
}
if (-not [string]::IsNullOrWhiteSpace($DisplayName)) {
    $manifestDocument.Package.Properties.DisplayName = $DisplayName
    $visualElements = $manifestDocument.SelectSingleNode('//*[local-name()="VisualElements"]')
    if ($visualElements) {
        $visualElements.SetAttribute('DisplayName', $DisplayName)
    }
}
$effectivePackageName = $manifestDocument.Package.Identity.Name
$manifest = $manifestDocument.OuterXml
$manifestPath = Join-Path $staging "AppxManifest.xml"
[System.IO.File]::WriteAllText($manifestPath, $manifest, [System.Text.UTF8Encoding]::new($false))

if ([string]::IsNullOrWhiteSpace($SdkRoot)) {
    $SdkRoot = "${env:ProgramFiles(x86)}\Windows Kits\10\bin"
}
$sdk = Get-ChildItem -Path $SdkRoot -Directory -ErrorAction SilentlyContinue |
    Where-Object {
        $_.Name -match '^\d+\.\d+\.\d+\.\d+$' -and
        (Test-Path (Join-Path $_.FullName "x64\makeappx.exe")) -and
        (Test-Path (Join-Path $_.FullName "x64\signtool.exe"))
    } |
    Sort-Object { [version]$_.Name } -Descending |
    Select-Object -First 1
if (-not $sdk) {
    throw "Windows SDK build tools were not found under $SdkRoot"
}
$toolDirectory = Join-Path $sdk.FullName "x64"
$makeAppx = Join-Path $toolDirectory "makeappx.exe"
$makePri = Join-Path $toolDirectory "makepri.exe"
$signTool = Join-Path $toolDirectory "signtool.exe"
foreach ($tool in @($makeAppx, $signTool)) {
    if (-not (Test-Path $tool)) {
        throw "Required Windows SDK tool not found: $tool"
    }
}

New-Item -ItemType Directory -Force -Path $OutputDirectory | Out-Null

if (Test-Path $makePri) {
    $priConfig = Join-Path $OutputDirectory "priconfig.xml"
    & $makePri createconfig /cf $priConfig /dq en-US /o
    if ($LASTEXITCODE -ne 0) {
        throw "makepri createconfig failed with exit code $LASTEXITCODE"
    }
    & $makePri new /pr $staging /cf $priConfig /mn $manifestPath /of (Join-Path $staging "resources.pri") /in $effectivePackageName /o
    if ($LASTEXITCODE -ne 0) {
        throw "makepri new failed with exit code $LASTEXITCODE"
    }
    Remove-Item -Force $priConfig -ErrorAction SilentlyContinue
}

$msixName = if (-not [string]::IsNullOrWhiteSpace($OutputFileName)) {
    $OutputFileName
} else {
    "StremioRS-{0}-x64.msix" -f $Version
}
$msix = Join-Path $OutputDirectory $msixName
if (Test-Path $msix) {
    Remove-Item -Force $msix
}
& $makeAppx pack /d $staging /p $msix
if ($LASTEXITCODE -ne 0 -or -not (Test-Path $msix)) {
    throw "makeappx failed with exit code $LASTEXITCODE"
}

if ($Unsigned) {
    Write-Host "Built unsigned MSIX package for Microsoft Store submission: $msix"
    Write-Output $msix
    return
}

$temporaryPfx = $null
$testCertificate = $null
try {
    if ($PfxPath) {
        if (-not (Test-Path $PfxPath)) {
            throw "Signing certificate not found: $PfxPath"
        }
        $signingPfx = $PfxPath
        $password = $PfxPassword
    } else {
        $testCertificate = New-SelfSignedCertificate `
            -Type CodeSigningCert `
            -Subject "CN=StremioRS" `
            -KeyExportPolicy Exportable `
            -CertStoreLocation "Cert:\CurrentUser\My"
        $password = [Guid]::NewGuid().ToString("N")
        $temporaryPfx = Join-Path ([System.IO.Path]::GetTempPath()) ("StremioRS-" + [Guid]::NewGuid().ToString("N") + ".pfx")
        $pfxBytes = $testCertificate.Export([System.Security.Cryptography.X509Certificates.X509ContentType]::Pfx, $password)
        [System.IO.File]::WriteAllBytes($temporaryPfx, $pfxBytes)
        $signingPfx = $temporaryPfx
        $certificatePath = Join-Path $OutputDirectory "StremioRS-Test-Certificate.cer"
        $certBytes = $testCertificate.Export([System.Security.Cryptography.X509Certificates.X509ContentType]::Cert)
        [System.IO.File]::WriteAllBytes($certificatePath, $certBytes)
        Write-Host "Using a temporary test certificate. Install StremioRS-Test-Certificate.cer to trust this test package."
    }

    & $signTool sign /f $signingPfx /p $password /fd sha256 $msix
    if ($LASTEXITCODE -ne 0) {
        throw "signtool failed with exit code $LASTEXITCODE"
    }
}
finally {
    if ($temporaryPfx -and (Test-Path $temporaryPfx)) {
        Remove-Item -Force $temporaryPfx
    }
    if ($testCertificate) {
        Remove-Item "Cert:\CurrentUser\My\$($testCertificate.Thumbprint)" -ErrorAction SilentlyContinue
    }
}

Write-Output $msix
