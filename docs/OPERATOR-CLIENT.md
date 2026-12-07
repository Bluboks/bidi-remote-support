# Bid-i 원격지원 상담원 안내

Track 2A 산출물은 내부 검증 전용 미서명 Windows x64 포터블 앱이다. 고객 다운로드 및 GitHub Release는 열지 않는다. 승인된 Windows 11 실기 확인은 별도 Track 2B에서 수행한다.

1. 상담원은 표준 RustDesk 클라이언트의 ID 서버를 `remote.bidi.co.kr`, 릴레이 서버를 `remote.bidi.co.kr:21117`, Key를 QA 환경에 대응하는 공개키로 설정한다. 공개키는 상담원 본인 확인 수단이 아니다.
2. 고객이 알려준 지원번호로 연결을 요청한다. 고객에게 통화 또는 공식 문의 창구에서 확인 가능한 요청자 이름과 ID를 알려준다. 고객이 앱에서 수락하기 전에는 화면을 공유하지 않는다.
3. 고객이 연결 끊기를 누르거나 창을 닫으면 접속이 종료된다. Windows 관리자 권한 확인·암호 입력은 고객이 Windows 확인 창에서 직접 처리한다. 관리자 권한으로 다시 열 때 세션은 이어지지 않으며, 새 창에서 지원번호를 다시 확인한다.

UAC로 다시 열 때는 처음 받은 포터블 EXE를 Windows가 직접 실행한다. 관리자 복사본은 Administrators/SYSTEM만 수정할 수 있는 임시 위치에서 새로 풀고 창 종료 시 지운다. 권한 상승이나 요청자를 대신 승인하는 원격 명령은 받지 않는다.

고객 앱은 수신 전용이다. 설치, 시작프로그램 등록, Windows 백그라운드 서비스 등록, 무인 접속, LAN 탐색, 직접 IP 리스너, 파일 전송, 오디오, 화면 가림, 재시작, 터미널, 카메라, 터널, 프린터를 사용하지 않는다. Git으로 배포되는 일반 RustDesk 소스에 영향이 없도록 Windows 포크 기능에만 적용한다.

## 지원번호 기준

`hbb_common`의 `Config::get_auto_id`는 Windows에서 MAC 하위 4바이트를 `0x1FFFFFFF`로 마스킹하여 0~536870911 숫자를 만든다. [서버 1.1.16의 UDP RegisterPk](https://github.com/rustdesk/rustdesk-server/blob/73523b31cfd25d77dee862e6fc9f5e1fb5e485ef/src/rendezvous_server.rs#L342-L357)는 6자리 미만을 `UUID_MISMATCH`로 반환한다. 클라이언트 `rendezvous_mediator.rs`의 `handle_resp` → `handle_uuid_mismatch` → `Config::update_id` 경로는 1000000000 이상 2000000000 미만을 다시 배정한다. 등록 가능한 값은 **6~10자리**이며 정확한 합집합은 **100000~536870911 또는 1000000000~1999999999**다. 가운데 공백은 오른쪽에서 세 자리마다 표시하며 복사 값에는 넣지 않는다.

## Windows x64 빌드와 QA

[UPSTREAM.md](../UPSTREAM.md)의 소스 태그와 서브모듈을 체크아웃한다. [.github/workflows/build-windows-portable.yml](../.github/workflows/build-windows-portable.yml)의 Windows 빌드 및 브리지 순서가 재현 절차다. `windows-latest`의 Visual Studio 2026 CMake 생성기를 핀된 Flutter 3.24.5에서 선택하도록 [공식 Flutter 변경](https://chromium.googlesource.com/external/github.com/flutter/flutter/+/7b1bafec82739df5387069e21b021e5d4add5f9a)의 생성기 매핑을 백포트했다. Windows 네이티브 의존성을 컴파일하기 전에 생성기와 C++ 구성 시험을 실행한다. `BIDI_SUPPORT=1`, `RENDEZVOUS_SERVER=remote.bidi.co.kr`, `RS_PUB_KEY=<공개키만>`, `BIDI_SIGN_MODE=none`, `BIDI_SOURCE_TAG=<정확한 태그>`를 지정한다. 호스트·키를 바꾸려면 클라이언트를 재빌드해야 하므로 서버 이관에서는 동일 DNS 이름과 동일 키를 보존한다.

CI는 `-unsigned.exe`, `SHA256SUMS.txt`, `release-manifest.json`을 1일 보관 아티팩트로만 업로드한다. QA 수령자는 실행 ID와 소스 SHA로 아티팩트를 선택하고 격리 경로에 내려받는다. EXE의 SHA-256과 바이트 수, `signed:false`, 소스 태그·커밋, 공개키 SHA-256 및 정확한 파일 세트를 확인한다. 확인 즉시 해당 GitHub Actions 아티팩트를 삭제하고 ID 재조회 404와 해당 실행의 EXE 아티팩트 0건을 확인한다. 개인키는 Git, GitHub 설정, 빌드 입력에 전달하지 않는다. 이 단계의 Git 변수와 [QA 공개키](../scripts/bidi/qa-public-key.txt)는 일치해야 한다. QA 수령 명령은 `python3 scripts/bidi/receive-qa.py <run-id> <full-commit>`이다. 이 검증 빌드는 격리 공개키를 사용하며 운영 키로 만든 산출물이 아니다.

서명 스크립트에는 2단계용 `pfx`, `azure-artifact-signing` 모드가 있다. PFX는 실행기 인증서 저장소에 별도로 가져온 후 지문을 지정하고, Azure는 Artifact Signing DLL과 프로필 메타데이터를 별도로 공급한다. 둘 다 SignTool 실행 성공, 실제 Authenticode 유효성, 게시자와 타임스탬프를 검증한다. 현 단계 워크플로는 `none`으로 고정한다.
