// Bid-i modifications, 2026-12-07. AGPL-3.0, see UPSTREAM.md.
String? formatBidiSupportId(String value) {
  if (!RegExp(r'^[1-9][0-9]{5,9}$').hasMatch(value)) return null;
  final number = int.parse(value);
  // Windows auto ID (29 bits), or the decimal replacement following a conflict.
  if (number > 536870911 && (number < 1000000000 || number > 1999999999)) {
    return null;
  }
  final first = (value.length - 1) % 3 + 1;
  return [
    value.substring(0, first),
    for (var i = first; i < value.length; i += 3) value.substring(i, i + 3),
  ].join(' ');
}
