/// Recognising kinds of device, such as drones and trackers, from what they advertise.
library;

import 'package:et_app_host/et_app_host.dart';
import 'package:flutter/services.dart';
import 'package:yaml/yaml.dart';

/// A company identifier, in either case.
final RegExp _companyId = RegExp(r'^[0-9a-fA-F]{4}$');

/// A UUID's full 128-bit form, in lowercase.
final RegExp _fullUuid = RegExp(
  r'^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$',
);

/// A UUID's 16-bit SIG short form, in lowercase.
final RegExp _shortUuid = RegExp(r'^[0-9a-f]{4}$');

/// What kind of device a signature recognises.
enum SignatureKind {
  /// An unmanned aircraft, recognised by its Remote ID broadcast.
  drone,

  /// An item tracker that reports its place through a finding network.
  tracker,
}

/// One thing an advertisement can carry that gives a kind of device away.
sealed class Clue {
  const Clue();

  /// Read a clue from its parsed YAML form, throwing [FormatException] when [yaml] is not one.
  ///
  /// The form names one of `service`, `manufacturer` or `serviceData`. A UUID may be a 16-bit SIG short form such as
  /// `feed`; a company identifier is four hex digits. `manufacturer` and `serviceData` may add `data`, hex bytes the
  /// payload must start with, and `mask`, as many hex bytes again, which keeps only the bits of each that are compared.
  factory Clue.fromYaml(Object? yaml) => switch (yaml) {
    {'service': final String uuid} && Map(length: 1) => ServiceClue(
      _uuidOf(uuid),
    ),
    {'manufacturer': final String company} => ManufacturerClue(
      _companyOf(company),
      _prefixOf(yaml, 'manufacturer'),
    ),
    {'serviceData': final String uuid} => ServiceDataClue(
      _uuidOf(uuid),
      _prefixOf(yaml, 'serviceData'),
    ),
    _ => throw FormatException('not a clue', yaml),
  };

  /// Whether [observation] carries this clue.
  bool foundIn(Observation observation);
}

/// A service UUID, advertised in the service list or as service data.
final class ServiceClue extends Clue {
  /// Look for the service [uuid], a full 128-bit lowercase string.
  const ServiceClue(this.uuid);

  /// The service UUID, as a full 128-bit lowercase string.
  final String uuid;

  @override
  bool foundIn(Observation observation) =>
      observation.services.contains(uuid) ||
      observation.serviceData.containsKey(uuid);
}

/// Manufacturer data from one company, starting with given bits.
final class ManufacturerClue extends Clue {
  /// Look for manufacturer data from [companyId] whose payload starts with [prefix].
  const ManufacturerClue(this.companyId, this.prefix);

  /// The Bluetooth SIG company identifier.
  final int companyId;

  /// What the payload must start with.
  final PayloadPrefix prefix;

  @override
  bool foundIn(Observation observation) {
    final payload = observation.manufacturerData[companyId];
    return payload != null && prefix.starts(payload);
  }
}

/// Service data for one service, starting with given bits.
final class ServiceDataClue extends Clue {
  /// Look for service data for [uuid] whose payload starts with [prefix].
  const ServiceDataClue(this.uuid, this.prefix);

  /// The service UUID, as a full 128-bit lowercase string.
  final String uuid;

  /// What the payload must start with.
  final PayloadPrefix prefix;

  @override
  bool foundIn(Observation observation) {
    final payload = observation.serviceData[uuid];
    return payload != null && prefix.starts(payload);
  }
}

/// Bytes a payload must start with, compared only in the bits a mask keeps.
final class PayloadPrefix {
  /// Match payloads that start with [data] in the bits [mask] keeps; an empty [data] matches every payload.
  PayloadPrefix(this.data, this.mask) {
    if (data.length != mask.length) {
      throw FormatException('a mask is not as long as its data', mask);
    }
  }

  /// The bytes the payload must start with.
  final List<int> data;

  /// Which bits of each byte of [data] are compared.
  final List<int> mask;

  /// Whether [payload] starts with [data] in the bits [mask] keeps.
  bool starts(List<int> payload) {
    if (payload.length < data.length) {
      return false;
    }
    for (var at = 0; at < data.length; at += 1) {
      if ((payload[at] & mask[at]) != (data[at] & mask[at])) {
        return false;
      }
    }
    return true;
  }
}

/// The `data` and `mask` of the clue [yaml] names by [key], which may hold no other keys.
PayloadPrefix _prefixOf(Map<Object?, Object?> yaml, String key) {
  if (yaml.keys.any((name) => !{key, 'data', 'mask'}.contains(name))) {
    throw FormatException('not a clue', yaml);
  }
  final data = bytesOfHex(yaml['data'] ?? '');
  final mask = yaml.containsKey('mask')
      ? bytesOfHex(yaml['mask'])
      : List.filled(data.length, 0xff);
  return PayloadPrefix(data, mask);
}

/// A kind of device and the clues, any one of which gives it away.
final class Signature {
  /// Recognise [label], a [kind] of device, by any of [anyOf].
  const Signature({
    required this.id,
    required this.label,
    required this.kind,
    required this.anyOf,
  });

  /// Read a signature from its parsed YAML form, throwing [FormatException] when [yaml] is not one.
  factory Signature.fromYaml(Object? yaml) {
    if (yaml
        case {
          'id': final String id,
          'label': final String label,
          'kind': final String kind,
          'anyOf': final List<Object?> anyOf,
        }
        when anyOf.isNotEmpty) {
      return Signature(
        id: id,
        label: label,
        kind: SignatureKind.values.firstWhere(
          (known) => known.name == kind,
          orElse: () => throw FormatException('not a kind of device', kind),
        ),
        anyOf: [for (final clue in anyOf) Clue.fromYaml(clue)],
      );
    }
    throw FormatException('not a signature', yaml);
  }

  /// A name for the signature that stays the same when its label is reworded.
  final String id;

  /// What to call a device it recognises.
  final String label;

  /// The kind of device it recognises.
  final SignatureKind kind;

  /// The clues, any one of which is enough.
  final List<Clue> anyOf;

  /// Whether [observation] carries any of its clues.
  bool foundIn(Observation observation) =>
      anyOf.any((clue) => clue.foundIn(observation));
}

/// Every signature Airscope knows.
final class SignatureSet {
  /// Recognise devices by [signatures].
  const SignatureSet(this.signatures);

  /// Read a set from its YAML text, throwing [FormatException] when [text] is not one or two signatures share an id.
  factory SignatureSet.parse(String text) {
    if (loadYaml(text) case {'signatures': final List<Object?> list}) {
      final signatures = [for (final yaml in list) Signature.fromYaml(yaml)];
      final ids = <String>{};
      for (final signature in signatures) {
        if (!ids.add(signature.id)) {
          throw FormatException('a signature id is used twice', signature.id);
        }
      }
      return SignatureSet(signatures);
    }
    throw FormatException('not a signature set', text);
  }

  /// The asset Airscope's own signatures ship in, as the app bundles it.
  static const String asset = 'packages/airscope/assets/signatures.yaml';

  /// Read Airscope's own signatures from [bundle].
  static Future<SignatureSet> load(AssetBundle bundle) async =>
      SignatureSet.parse(await bundle.loadString(asset));

  /// The signatures, in the order they are listed.
  final List<Signature> signatures;

  /// The signatures [observation] matches, in the order they are listed.
  Iterable<Signature> matching(Observation observation) =>
      signatures.where((signature) => signature.foundIn(observation));
}

/// The full 128-bit lowercase form of [uuid], which may be a 16-bit SIG short form.
String _uuidOf(String uuid) {
  final lower = uuid.toLowerCase();
  if (_shortUuid.hasMatch(lower)) {
    return '0000$lower-0000-1000-8000-00805f9b34fb';
  }
  if (_fullUuid.hasMatch(lower)) {
    return lower;
  }
  throw FormatException('not a UUID', uuid);
}

/// The company identifier [company] spells in four hex digits.
int _companyOf(String company) {
  if (!_companyId.hasMatch(company)) {
    throw FormatException('not a company identifier', company);
  }
  return int.parse(company, radix: 16);
}
