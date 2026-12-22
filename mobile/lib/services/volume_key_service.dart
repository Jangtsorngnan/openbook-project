import 'dart:async';

import 'package:flutter/services.dart';

enum VolumeKeyDirection { up, down }

/// Android 硬件音量键翻页通道（在 iOS 或测试环境静默降级）。
class VolumeKeyService {
  VolumeKeyService._() {
    _channel.setMethodCallHandler(_handleMethodCall);
  }

  static final VolumeKeyService instance = VolumeKeyService._();
  static const MethodChannel _channel = MethodChannel('dev.openbook/volume_keys');

  final StreamController<VolumeKeyDirection> _controller =
      StreamController<VolumeKeyDirection>.broadcast();

  Stream<VolumeKeyDirection> get events => _controller.stream;

  Future<void> setEnabled(bool enabled) async {
    try {
      await _channel.invokeMethod<void>('setEnabled', enabled);
    } on MissingPluginException {
      // Safe no-op on platforms without volume key interception (e.g. iOS / tests).
    } on PlatformException {
      // Ignore platform channel errors gracefully.
    }
  }

  Future<void> _handleMethodCall(MethodCall call) async {
    if (call.method == 'onVolumeKey') {
      final arg = call.arguments?.toString();
      if (arg == 'up') {
        _controller.add(VolumeKeyDirection.up);
      } else if (arg == 'down') {
        _controller.add(VolumeKeyDirection.down);
      }
    }
  }
}
