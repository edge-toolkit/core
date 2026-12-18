/// Who made a device, from the identifiers its broadcasts carry.
library;

import 'bluetooth_companies.dart';

/// The company the Bluetooth SIG assigned [companyId] to, or `0xNNNN` when the table does not know it.
String bluetoothCompanyName(int companyId) =>
    bluetoothCompanies[companyId] ??
    '0x${companyId.toRadixString(16).padLeft(4, '0').toUpperCase()}';
