/// Who made a device, from the identifiers its broadcasts carry.
library;

/// A starter set of Bluetooth SIG company identifiers, until the full assigned-numbers table is generated.
const Map<int, String> _bluetoothCompanies = {
  0x0002: 'Intel',
  0x0006: 'Microsoft',
  0x000F: 'Broadcom',
  0x004C: 'Apple',
  0x0059: 'Nordic Semiconductor',
  0x0075: 'Samsung',
  0x0087: 'Garmin',
  0x00E0: 'Google',
};

/// The company the Bluetooth SIG assigned [companyId] to, or `0xNNNN` when the table does not know it.
String bluetoothCompanyName(int companyId) =>
    _bluetoothCompanies[companyId] ??
    '0x${companyId.toRadixString(16).padLeft(4, '0').toUpperCase()}';
