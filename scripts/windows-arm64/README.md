# 네이티브 Windows on Arm (ARM64) 개발

이 문서는 유지 관리자의 기준 개발 PC 한 대(Windows 11 on Arm, MSVC 대신 llvm-mingw로 빌드)의 구성을 적은 것입니다.
프로젝트를 빌드하는 데 필요한 것은 아닙니다. Windows on Arm에서도 x86_64에서도 표준 툴체인으로 빌드하며, 그 준비는
[개발 환경과 검증](../../docs/development.md)에 있습니다.

이 구성에서는 Windows 11 on Arm에서 네이티브로 빌드하고 테스트합니다. 툴체인 어디에도 x64 에뮬레이션이 필요하지 않습니다.

| 구성 요소 | 네이티브 ARM64 선택지 | 비고 |
| :--- | :--- | :--- |
| Rust | `stable-aarch64-pc-windows-gnullvm` + [llvm-mingw](https://github.com/mstorsjo/llvm-mingw/releases) `ucrt-aarch64` (`~/.local` 아래에 압축 해제) | Windows SDK가 필요 없습니다. `cc`가 번들 C 코드(SQLite, ring)를 `aarch64-w64-mingw32-clang`으로 빌드합니다. MSVC를 쓰려면 VS ARM64 C++ 도구와 Windows 11 SDK를 갖춘 `stable-aarch64-pc-windows-msvc`를 씁니다. |
| Node.js | 공식 `win-arm64` 설치 프로그램 (≥ 24) | `.ts` 스크립트를 그대로 실행합니다(타입 제거). |
| .NET | 공식 .NET 11 SDK `win-arm64` 설치 프로그램(`winget install Microsoft.DotNet.SDK.11 --architecture arm64`), 시스템 전역 설치(`C:\Program Files\dotnet`), 워크로드 `maui-android`(`dotnet workload install maui-android`, 관리자 권한) | `Hz46.Core` / `Hz46.Tests`와 WinUI 3 Windows 앱(`apps/native/winui`, `win-arm64`·`win-x64`)은 SDK만으로 빌드됩니다. MAUI 앱은 Android 헤드만 있고, 워크로드에 든 네이티브 win-arm64 AOT 크로스 컴파일러를 씁니다. 예전에 설치한 `maui-windows` 워크로드는 더 쓰지 않습니다. |
| JDK (Android) | [Microsoft Build of OpenJDK](https://learn.microsoft.com/java/openjdk/download) **21** `windows-aarch64` MSI (`C:\Program Files\Microsoft\jdk-21.*`) | 21은 .NET 11 for Android가 쓰는 버전입니다. 다른 JDK가 함께 설치되어 있어도 `Enter-DevShell.ps1`이 `JAVA_HOME`을 21로 맞춥니다. |
| Android SDK | 시스템 전역 `C:\Program Files (x86)\Android\android-sdk`(Visual Studio가 쓰는 위치). `dotnet build <android project> -t:InstallAndroidDependencies -f net11.0-android -p:AndroidSdkDirectory=… -p:JavaSdkDirectory=… -p:AcceptAndroidSDKLicenses=True`(관리자 권한)로 설치. .NET 11은 Android 17 플랫폼(`platforms;android-37.0`)과 `build-tools;37.0.0`을 씁니다 | Google은 `platform-tools` / `build-tools`(adb, aapt2, zipalign)를 Windows x64용으로만 배포하므로, 이 도구들은 Windows x64 에뮬레이션으로 실행됩니다. Android 에뮬레이터는 그동안 Windows on Arm 호스트를 지원하지 않았으니 실제 기기(USB 또는 Wi-Fi 디버깅)에 배포하세요. `Enter-DevShell.ps1`이 `ANDROID_HOME`을 설정합니다. |
| PostgreSQL | `Install-PostgresArm64.ps1`이 시스템 전역에 설치하는 네이티브 ARM64 빌드 | **공식 Windows ARM64 PostgreSQL 설치 프로그램은 없습니다.** EnterpriseDB는 Windows x86-64용만 배포하며, Arm에서는 에뮬레이션으로 실행됩니다. 이 스크립트는 공식 소스를 MSYS2 `clangarm64`로 빌드한 패키지를 EDB 설치 프로그램과 같은 구조로 설치합니다. |

## PostgreSQL 배치 (시스템 전역)

| 항목 | 값 |
| :--- | :--- |
| 바이너리 | `C:\Program Files\PostgreSQL\18\{bin,lib,share}` |
| 클러스터 | `C:\Program Files\PostgreSQL\18\data` (UTF-8, builtin `C.UTF-8`, SCRAM-SHA-256, 체크섬) |
| 서비스 | `postgresql-18`, 자동 시작, `NT AUTHORITY\NetworkService` 계정으로 실행 |
| 수신 | `localhost:5432`만 |
| 슈퍼유저 | `postgres`. 생성된 암호는 설치한 사용자만 읽을 수 있는 `%APPDATA%\postgresql\pgpass.conf`에만 있습니다 |

## 스크립트

```powershell
# 1. llvm-mingw / cargo / .NET / psql을 PATH에 올리고(PGPASSFILE, JAVA_HOME, ANDROID_HOME도 설정) 모든 도구가 ARM64인지 확인
. scripts/windows-arm64/Enter-DevShell.ps1

# 2. PostgreSQL을 시스템 전역에 설치 (관리자 권한 PowerShell)
pwsh scripts/windows-arm64/Install-PostgresArm64.ps1
#    나중에: -BinariesOnly로 제자리 업그레이드, -Uninstall [-RemoveData]로 제거

# 3. 테스트용 역할/데이터베이스 생성 (hz46 / hz46_test, 암호는 pgpass.conf에)
pwsh scripts/windows-arm64/TestPostgres.ps1 init

# 4. 저장소 테스트를 내장 엔진과 PostgreSQL 모두에서 실행
$env:HZ_TEST_DATABASE_URL = 'postgres://hz46@localhost:5432/hz46_test'
cargo test -p hz-core -p hz-storage -p hz-scheduler

# 5. 테스트마다 스키마(hz_test_<시각>_<id>)가 하나씩 생기고, 하네스가 첫 테스트 때 3시간이 지난 것(과 시각 없는 옛 이름)을 지워서
#    최근 3시간 동안 돌린 분량만 남습니다.
#    곧바로 비우려면 데이터베이스만 새로 만듭니다(역할과 암호는 그대로)
pwsh scripts/windows-arm64/TestPostgres.ps1 reset
```

`Install-PostgresArm64.ps1`은 `clangarm64` 저장소 데이터베이스에서 패키지의 전체 의존성 집합을 구하고, 모든 압축
파일의 SHA-256을 그 데이터베이스와 대조합니다. 또 모든 `.exe`/`.dll`이 ARM64 PE 이미지(머신 `0xAA64`)인지, 서버와
도구의 DLL import가 모두 해결되는지 확인합니다.

`PGPASSFILE`이 중요합니다. libpq(`psql`)는 기본으로 `%APPDATA%\postgresql\pgpass.conf`를 읽지만, sqlx는 Windows에서
`%APPDATA%\postgres\pgpass.conf`를 찾습니다. `Enter-DevShell.ps1`이 두 쪽 모두 libpq의 파일을 가리키게 하므로 암호
파일은 하나만 있으면 됩니다.

## 자체 호스팅 GitHub Actions 러너

> 자체 호스팅 러너는 **비공개 사본에서만** 등록하세요. 공개 저장소에 등록하면 바깥에서 온 풀 리퀘스트가 워크플로를
> 고쳐서 이 PC에서 코드를 돌릴 수 있어요. 공개 저장소의 CI는 GitHub 호스티드 러너에서 돌아요.

이 구성을 갖춘 PC를 저장소의 자체 호스팅 러너로 등록하면, 비공개 저장소의 CI가 GitHub 호스티드 러너 시간을 쓰지 않고
그 PC에서 돕니다.

| 항목 | 값 |
| :--- | :--- |
| 설치 위치 | 사용자 프로필 아래 `$HOME\actions-runner`. [actions/runner 릴리스](https://github.com/actions/runner/releases)의 `actions-runner-win-arm64-<버전>.zip`을 릴리스 노트의 SHA-256과 대조한 뒤, 관리자 권한이 아닌 셸에서 압축을 풉니다. 그러면 파일 소유자가 PC 사용자가 되고 프로필의 권한(사용자, SYSTEM, Administrators)을 물려받습니다. `C:\` 바로 아래에 두면 로그인한 모든 계정이 러너 파일을 고칠 수 있는 권한을 물려받습니다 |
| 레이블 | `self-hosted`, `Windows`, `ARM64`(기본) + `hz46-win-arm64` |
| 실행 계정 | PC 사용자, 관리자 권한 없음. 서비스로 설치하지 않습니다. 서비스 계정(`NetworkService`)은 사용자의 툴체인(`~/.rustup`, llvm-mingw, `pgpass.conf`)을 볼 수 없습니다 |
| 우선순위 | `BelowNormal`. 작업이 물려받으므로 빌드가 데스크톱 작업에 양보합니다 |
| 저장소 변수 | `HZ_SELF_HOSTED_RUNNER` = 러너 레이블(`hz46-win-arm64`) |

```powershell
# 등록: 저장소 관리자 권한이 있는 gh로 등록 토큰(1시간 유효)을 받아 넘깁니다
cd $HOME\actions-runner
.\config.cmd --unattended --url https://github.com/<owner>/<repo> --labels hz46-win-arm64 --work _work `
  --token (gh api -X POST repos/<owner>/<repo>/actions/runners/registration-token --jq .token)
gh variable set HZ_SELF_HOSTED_RUNNER --body hz46-win-arm64

# 실행: 탐색기에서 start-runner.cmd를 열거나, 관리자 권한이 아닌 셸에서 실행합니다
& $HOME\actions-runner\start-runner.cmd
```

`start-runner.cmd`는 `start "GitHub Actions runner (46Hz)" /min /belownormal "%~dp0run.cmd"` 한 줄입니다. 관리자
권한 셸에서 띄우면 작업도 관리자 권한으로 돌기 때문에, 그런 셸에서는 `explorer.exe $HOME\actions-runner\start-runner.cmd`로
띄웁니다. 그러면 탐색기의 일반 권한으로 실행됩니다. 멈출 때는 러너 창을 닫습니다.

로그인할 때 자동으로 띄우려면 사용자 시작프로그램 폴더에 `start-runner.cmd` 바로 가기를 둡니다. 로그인하면 탐색기가
이 바로 가기를 일반 권한으로 실행하므로, 재부팅이나 로그아웃 뒤에도 러너가 관리자 권한 없이 최소화 창에서 다시
돕니다. 러너가 강제로 종료된 직후에 다시 띄워도 세션 충돌 없이 바로 연결됩니다.

```powershell
# 로그인할 때 자동 실행: 시작프로그램 폴더에 바로 가기를 만듭니다 (WindowStyle 7 = 최소화)
$lnk = Join-Path ([Environment]::GetFolderPath('Startup')) 'GitHub Actions runner (46Hz).lnk'
$shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk)
$shortcut.TargetPath = "$HOME\actions-runner\start-runner.cmd"
$shortcut.WorkingDirectory = "$HOME\actions-runner"
$shortcut.WindowStyle = 7
$shortcut.Save()
```

러너를 다른 폴더로 옮길 때는 러너가 쉬고 있을 때 러너 창을 닫고, 폴더를 통째로 옮긴 뒤 바로 가기의 두 경로를 고쳐서
다시 띄웁니다. 작업 폴더(`_work`)는 상대 경로라 다시 등록하지 않아도 됩니다. 옮긴 뒤 첫 실행은 Rust 작업 공간 크레이트를
다시 빌드합니다.

CI 동작:

- `ci.yml`의 플랫폼 무관 작업(Rust fmt·clippy, SQLite·PostgreSQL 테스트와 `verify_backend`, 공유 계약, 웹,
  `Hz46.Tests`)과 `maui-windows-arm64.yml`, `winui-windows-arm64.yml`이 이 러너에서 돕니다. Docker, compose, 정적
  Linux 바이너리 작업에는 GitHub 호스티드 Linux 러너가 필요해서 그동안 건너뜁니다.
- `winui-windows-arm64.yml`의 `verify_winui`는 WinUI 앱 창을 띄워 UI 자동화로 확인합니다. 그래서 러너는 위처럼
  로그인한 데스크톱 세션에서 돌아야 하고(서비스로는 창을 띄울 수 없습니다), 실행 중에는 앱 창이 15초쯤 잠깐
  나타났다 닫힙니다. 앱은 임시 프로필(`HZ46_DATA_DIR`)로 떠서 이 PC 사용자의 `%LOCALAPPDATA%\46Hz`를 읽거나 쓰지
  않습니다. 다만 그 PC에서 `Hz46.WinUI.exe`가 하나라도 열려 있으면 검사는 실패하므로(다른 창을 잘못 검사하지 않도록),
  CI가 도는 동안에는 앱을 닫아 둡니다.
- 유지 관리자는 PR 없이 main에 바로 커밋하므로, 이 러너에서는 워크플로가 main push와 수동 실행
  (`gh workflow run <파일>`)에서 돕니다. 러너가 한 대뿐이라 실행은 차례로 쌓입니다.
- Mandatory ASLR을 시스템 전체에 강제로 켠 PC에서는 Git Bash가 fork하지 못합니다(자식 프로세스가
  `0xC0000142`로 종료). 원인은 DEP가 아니라 시스템 전체에 강제로 켠 Mandatory ASLR("이미지에 임의 주소 할당
  강제")이에요. 이 기능이 MSYS의 `msys-2.0.dll`을 다른 주소로 옮겨서 fork한 자식이 DLL 초기화에서 죽어요.
  관리자 PowerShell에서 `Add-GitBashAslrExceptions.ps1`을 한 번 실행하면 Git의 MSYS 프로그램(`<Git>\usr`의
  실행 파일)에만 이 기능을 끄고 Git Bash가 동작해요. 시스템 전체 설정은 그대로 두고,
  바꾸기 전 설정을 `%LOCALAPPDATA%\46Hz\exploit-protection-<시각>.xml`에 백업해요. `-WhatIf`는 바뀔 목록만 보여
  주고, `-Remove`는 되돌려요. Git for Windows를 업데이트한 뒤 fork 오류가 다시 나면 새 프로그램이 생긴 것이니
  다시 실행해요. 보안 설정이라 PC 주인이 직접 실행하고, 에이전트는 실행하지 않아요.
- 그래도 자체 호스팅 러너에서는 `actions/checkout`(내부에서 Git Bash 스크립트인 `git submodule foreach`를 실행)
  대신 PowerShell과 git만으로 체크아웃하고, 단계는 bash 대신 pwsh로 실행합니다. CI가 이 예외에 기대지 않게 하려는
  것이에요. 두 셸에서 똑같이 실패하도록 각 run 단계는 명령 하나로 둡니다.
- 각 작업은 `.github/actions/windows-arm64-devshell`로 `Enter-DevShell.ps1`을 불러와, 개발 셸과 같은 툴체인으로
  빌드합니다. 툴체인·워크로드 설치, `rustup default`, 캐시 복원은 호스티드 러너에서만 하므로 PC 사용자의 rustup
  기본 툴체인과 `~/.cargo`, `~/.nuget`은 바뀌지 않습니다.
- 체크아웃마다 `target/`이 지워지므로 캐시 키마다 `<러너 폴더>\_work\_cargo\<키>`를 대상 디렉터리로 씁니다.
  언제 지워도 되며, 지운 뒤 첫 실행만 처음부터 빌드합니다.
- PostgreSQL 작업은 서비스 컨테이너 대신 이 PC의 PostgreSQL을 `hz46` 역할(암호는 `pgpass.conf`)로 씁니다.
  데이터베이스는 CI 전용 `hz46_ci`이며, 실행마다 `TestPostgres.ps1 reset -Database hz46_ci`로 먼저 비웁니다. CI 실행이
  남기는 테스트 스키마가 개발용 `hz46_test`와 섞이지 않습니다.
- 공개 저장소에서는 모든 워크플로가 이 변수를 무시하고 호스티드 러너를 골라요. 하지만 그것만으로는 등록된 러너를
  지키지 못해요: 포크의 풀 리퀘스트가 워크플로 파일의 `runs-on`을 고칠 수 있어요. 그래서 공개 저장소에는 러너를
  등록하지 않아요(이 절 맨 위의 안내).

호스티드 러너로 되돌리려면 `gh variable delete HZ_SELF_HOSTED_RUNNER`를 실행합니다. 러너를 등록 해제하려면 시작프로그램
폴더의 바로 가기를 지우고 러너를 멈춘 뒤
`.\config.cmd remove --token (gh api -X POST repos/<owner>/<repo>/actions/runners/remove-token --jq .token)`을
실행합니다.
