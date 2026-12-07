import 'package:flutter_hbb/desktop/pages/bidi_support_id.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('formats the two registration paths and all supported digit widths', () {
    expect(formatBidiSupportId('100000'), '100 000');
    expect(formatBidiSupportId('1000000'), '1 000 000');
    expect(formatBidiSupportId('10000000'), '10 000 000');
    expect(formatBidiSupportId('536870911'), '536 870 911');
    expect(formatBidiSupportId('1000000000'), '1 000 000 000');
    expect(formatBidiSupportId('1999999999'), '1 999 999 999');
  });

  test('rejects unregistered short IDs, impossible ranges and invalid input', () {
    for (final value in ['0', '99999', '010000', '536870912', '999999999',
      '2000000000', '10000000000', '100-000', 'ab1234']) {
      expect(formatBidiSupportId(value), isNull, reason: value);
    }
  });
}
