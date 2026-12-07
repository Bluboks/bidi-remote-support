// Bid-i modifications, 2026-12-07. AGPL-3.0, see UPSTREAM.md.
import 'dart:async';
import 'dart:convert';
import 'dart:ui' show FontFeature;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:url_launcher/url_launcher.dart';
import 'package:window_manager/window_manager.dart';

import '../../models/platform_model.dart';
import 'bidi_support_id.dart';

const _blue = Color(0xff254f98);
const _pale = Color(0xffe8f0fb);
const _ink = Color(0xff1c2634);
const _muted = Color(0xff5e6978);
const _bg = Color(0xfff0f3f7);
const _line = Color(0xffdce2e9);
const _red = Color(0xffb42e35);
const _title = 'Bid-i 원격지원';

Future<void> runBidiSupport() async {
  await windowManager.ensureInitialized();
  String? startupError;
  try {
    await platformFFI.init('bidi-support');
    if (!bind.bidiEnabled()) throw StateError('Bid-i 네이티브 모듈이 아닙니다.');
  } catch (error, stack) {
    debugPrintStack(label: '$error', stackTrace: stack);
    startupError = error.toString();
  }
  runApp(MaterialApp(
    debugShowCheckedModeBanner: false,
    title: _title,
    theme: ThemeData(
      useMaterial3: true,
      colorScheme: ColorScheme.fromSeed(seedColor: _blue, primary: _blue),
      fontFamily: 'Malgun Gothic',
      scaffoldBackgroundColor: _bg,
    ),
    home: _SupportCard(startupError: startupError),
  ));
  await windowManager.waitUntilReadyToShow(
    const WindowOptions(
      title: _title,
      size: Size(440, 620),
      minimumSize: Size(410, 540),
      center: true,
    ),
    () async {
      await windowManager.show();
      await windowManager.focus();
    },
  );
}

class _SupportCard extends StatefulWidget {
  const _SupportCard({this.startupError});
  final String? startupError;

  @override
  State<_SupportCard> createState() => _SupportCardState();
}

class _SupportCardState extends State<_SupportCard> {
  Timer? _timer;
  Map<String, dynamic>? _snapshot;
  String? _error;
  String? _copiedId;
  bool _polling = false;
  bool _busy = false;
  int? _notifiedRequest;
  bool _promptOpen = false;

  @override
  void initState() {
    super.initState();
    if (widget.startupError == null) {
      _poll();
      _timer = Timer.periodic(const Duration(milliseconds: 500), (_) => _poll());
    }
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  void _report(Object error, StackTrace stack) {
    debugPrintStack(label: '$error', stackTrace: stack);
    if (mounted) setState(() => _error = error.toString());
  }

  Future<void> _poll() async {
    if (_polling) return;
    _polling = true;
    try {
      final snapshot = jsonDecode(await bind.bidiStatus()) as Map<String, dynamic>;
      if (mounted) {
        setState(() => _snapshot = snapshot);
        final requests = snapshot['requests'] as Map<String, dynamic>;
        if (requests.isEmpty) _notifiedRequest = null;
        if (!_promptOpen && !_busy && requests.isNotEmpty) {
          final entry = requests.entries.first;
          final request = entry.value as Map<String, dynamic>;
          final id = int.parse(entry.key);
          if (_notifiedRequest != id && request['sent'] == false) {
            _notifiedRequest = id;
            unawaited(_prompt(id, request));
          }
        }
      }
    } catch (error, stack) {
      if (mounted) setState(() => _snapshot = null);
      _report(error, stack);
    } finally {
      _polling = false;
    }
  }

  Future<void> _prompt(int id, Map<String, dynamic> request) async {
    if (!mounted) return;
    setState(() => _promptOpen = true);
    try {
      await windowManager.restore();
      await windowManager.show();
      await windowManager.focus();
      if (!mounted) return;
      final decision = await showDialog<bool>(
        context: context,
        barrierDismissible: false,
        builder: (context) => AlertDialog(
          title: const Text('원격지원 연결 요청이 도착했습니다'),
          content: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
            const Text('통화 또는 공식 문의 창구에서 안내받은 요청자 정보와 일치하는지 확인한 뒤 수락해 주세요.'),
            const SizedBox(height: 12),
            _requester(request),
          ]),
          actions: [
            TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('거절')),
            FilledButton(onPressed: () => Navigator.pop(context, true), child: const Text('수락')),
          ],
        ),
      );
      if (decision != null && mounted) {
        await _action(() => bind.bidiDecide(id: id, accept: decision));
      }
    } catch (error, stack) {
      _report(error, stack);
    } finally {
      if (mounted) setState(() => _promptOpen = false);
    }
  }

  Widget _requester(Map<String, dynamic> request) {
    final name = request['name'] as String;
    final peer = request['peer_id'] as String;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text('요청자 이름  ${name.isNotEmpty ? name : '제공되지 않음'}', maxLines: 2, overflow: TextOverflow.ellipsis),
        Text('요청자 ID  ${peer.isNotEmpty ? peer : '제공되지 않음'}', maxLines: 2, overflow: TextOverflow.ellipsis),
      ],
    );
  }

  Future<void> _action(Future<void> Function() action) async {
    if (_busy) return;
    setState(() {
      _error = null;
      _busy = true;
    });
    try {
      await action();
      await _poll();
    } catch (error, stack) {
      _report(error, stack);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _elevate() async {
    final kind = await bind.bidiElevationKind();
    if (!mounted) return;
    final alreadyElevated = kind == 'elevated';
    final explanation = switch (kind) {
      'elevated' => '이미 관리자 권한으로 실행 중입니다.',
      'consent' => '화면의 Windows 관리자 확인 창에서 직접 ‘예’를 눌러 주세요. 확인 후 원격지원 앱을 다시 엽니다.',
      'credentials' => '표준 계정에서는 Windows 확인 창에 관리자가 직접 자격 증명을 입력해야 합니다. 비밀번호를 요청자에게 알려주지 마세요.',
      _ => throw StateError('알 수 없는 Windows 관리자 권한 상태 $kind'),
    };
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('관리자 권한으로 다시 열기'),
        content: Text(explanation),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: Text(alreadyElevated ? '닫기' : '취소'),
          ),
          if (!alreadyElevated)
            FilledButton(
              onPressed: () => Navigator.pop(context, true),
              child: const Text('Windows 확인 열기'),
            ),
        ],
      ),
    );
    if (confirmed == true) await bind.bidiElevate();
  }

  Future<void> _license(String tag) async {
    final source = Uri.https('github.com', '/Bluboks/bidi-remote-support/tree/$tag');
    await showDialog<void>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('오픈소스 라이선스'),
        content: const Text(
          'GNU Affero General Public License v3.0\n\n'
          'RustDesk © Purslane Ltd. 및 기여자\n'
          'Bid-i 수정 · 2026-12-07\n'
          '이 빌드와 일치하는 소스와 빌드 절차를 공개합니다.',
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context), child: const Text('닫기')),
          FilledButton(
            onPressed: () {
              Navigator.pop(context);
              _action(() async {
                if (!await launchUrl(source)) {
                  throw StateError('소스 페이지를 열지 못했습니다. $source');
                }
              });
            },
            child: const Text('소스 보기'),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final snapshot = _snapshot;
    final rawId = snapshot?['id'] as String?;
    final ready = snapshot?['ready'] == true;
    final id = ready && rawId != null ? formatBidiSupportId(rawId) : null;
    final relayError = snapshot?['error'] as String?;
    final failure = widget.startupError ?? ((relayError?.isNotEmpty ?? false) ? relayError : null);
    final requests = (snapshot?['requests'] as Map<String, dynamic>?)
            ?.cast<String, Map<String, dynamic>>() ??
        const <String, Map<String, dynamic>>{};
    final status = failure != null
        ? '서버 연결 실패'
        : ready ? '연결 준비됨' : '서버 연결 중';

    return Scaffold(
      body: SafeArea(
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(20),
          child: Container(
            decoration: BoxDecoration(
              color: Colors.white,
              borderRadius: BorderRadius.circular(22),
              border: Border.all(color: _line),
            ),
            padding: const EdgeInsets.all(22),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Row(children: [
                  Container(
                    decoration: BoxDecoration(color: _blue, borderRadius: BorderRadius.circular(9)),
                    padding: const EdgeInsets.all(8),
                    child: const Icon(Icons.support_agent_rounded, color: Colors.white, size: 22),
                  ),
                  const SizedBox(width: 10),
                  const Text(_title, style: TextStyle(color: _ink, fontSize: 21, fontWeight: FontWeight.w800)),
                ]),
                const SizedBox(height: 12),
                Semantics(liveRegion: true, child: Text(status,
                    style: TextStyle(color: failure != null ? _red : _blue, fontWeight: FontWeight.w700))),
                if (failure != null) ...[
                  Text(failure, style: const TextStyle(color: _red)),
                  if (widget.startupError == null) ...[
                    const Text('방화벽에서 21115~21117/TCP와 21116/UDP를 허용하는지 확인해 주세요.'),
                    Align(
                      alignment: Alignment.centerLeft,
                      child: TextButton(onPressed: _busy ? null : () => _action(bind.bidiReconnect),
                          child: const Text('다시 연결')),
                    ),
                  ],
                ],
                const SizedBox(height: 18),
                Container(
                  padding: const EdgeInsets.all(16),
                  decoration: BoxDecoration(color: _pale, borderRadius: BorderRadius.circular(14)),
                  child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                    const Text('내 지원번호', style: TextStyle(color: _blue, fontWeight: FontWeight.w700)),
                    const SizedBox(height: 4),
                    Text(id ?? '—', style: const TextStyle(color: _ink, fontSize: 32,
                      fontFeatures: [FontFeature.tabularFigures()], fontWeight: FontWeight.w800)),
                    const SizedBox(height: 6),
                    FilledButton.icon(
                      onPressed: id == null || _busy ? null : () => _action(() async {
                        await Clipboard.setData(ClipboardData(text: rawId!));
                        if (mounted) setState(() => _copiedId = rawId);
                      }),
                      icon: Icon(_copiedId == rawId && id != null ? Icons.check : Icons.copy_rounded, size: 16),
                      label: Text(_copiedId == rawId && id != null ? '복사됨' : '지원번호 복사'),
                    ),
                  ]),
                ),
                const SizedBox(height: 12),
                const Text('상담원에게 지원번호를 알려주세요. 연결 요청이 오면 요청자 정보를 확인한 뒤 수락할 수 있습니다.',
                    style: TextStyle(color: _muted, height: 1.5)),
                for (final entry in requests.entries)
                  if (!_promptOpen || entry.value['authorized'] == true)
                    _request(int.parse(entry.key), entry.value),
                if (_error != null)
                  Semantics(liveRegion: true, child: Text(_error!, style: const TextStyle(color: _red))),
                const SizedBox(height: 12),
                const Divider(color: _line),
                Wrap(
                  spacing: 8,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    if (snapshot != null)
                      Text('${snapshot['version']}${snapshot['unsigned'] == true ? ' · 내부 시험·미서명' : ''}',
                          style: const TextStyle(color: _muted, fontSize: 12)),
                    if (snapshot?['source'] is String)
                      TextButton(onPressed: () => _license(snapshot!['source'] as String),
                          child: const Text('오픈소스 라이선스')),
                    TextButton(
                      onPressed: _busy || requests.isNotEmpty || snapshot == null ? null : () => _action(_elevate),
                      child: const Text('관리자 권한으로 다시 열기'),
                    ),
                  ],
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _request(int id, Map<String, dynamic> request) {
    final active = request['authorized'] == true;
    final sent = request['sent'] == true;
    final closeRequest = _busy
        ? null
        : () => _action(() => bind.bidiDecide(id: id, accept: false));
    return Container(
      margin: const EdgeInsets.only(top: 14),
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(border: Border.all(color: active ? _red : _line),
          borderRadius: BorderRadius.circular(12)),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Semantics(liveRegion: true, child: Text(
          active ? '원격 화면 공유가 진행 중입니다' : '원격지원 연결 요청이 도착했습니다',
          style: TextStyle(color: active ? _red : _ink, fontWeight: FontWeight.w800),
        )),
        _requester(request),
        if (!active)
          const Text('통화 또는 공식 문의 창구에서 안내받은 요청자 정보와 일치하는지 확인한 뒤 수락해 주세요.'),
        Wrap(spacing: 8, children: [
          if (active)
            FilledButton(
              style: FilledButton.styleFrom(
                backgroundColor: _red,
                foregroundColor: Colors.white,
              ),
              onPressed: closeRequest,
              child: const Text('연결 끊기'),
            )
          else ...[
            FilledButton(
              onPressed: _busy || sent ? null : () => _action(() => bind.bidiDecide(id: id, accept: true)),
              child: Text(sent ? '연결 승인 요청됨' : '수락'),
            ),
            OutlinedButton(
              style: OutlinedButton.styleFrom(foregroundColor: _red),
              onPressed: closeRequest,
              child: const Text('거절'),
            ),
          ],
        ]),
      ]),
    );
  }
}
