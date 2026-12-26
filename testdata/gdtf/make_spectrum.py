#!/usr/bin/env python3
"""Generate a deterministic synthetic BeamCraft Spectrum moving head."""
import importlib.util
import math
import os
import sys
import xml.etree.ElementTree as ET
import struct
import zlib
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
STAMP = (2026, 12, 18, 0, 0, 0)


def load_bench():
    path = os.path.join(HERE, 'make_bench_gdtf.py')
    spec = importlib.util.spec_from_file_location('bench_gdtf', path)
    module = importlib.util.module_from_spec(spec)
    sys.dont_write_bytecode = True
    spec.loader.exec_module(module)
    return module


def png(mask):
    size = 128 if mask == "petals" else 16
    rows = []
    for y in range(size):
        row = bytearray([0])
        for x in range(size):
            if mask == 'petals':
                u, v = (x + .5) / 64 - 1, (y + .5) / 64 - 1
                r = math.hypot(u, v)
                turn = math.atan2(v, u) + 1.45*r
                on = r < .105 or (.17 < r < .82 and math.cos(7*turn) > .05 + 3*(r-.48)**2)
                on |= .855 < r < .91 and math.cos(21*turn) > .35
            elif mask == 'dot':
                on = (x - 7.5) ** 2 + (y - 7.5) ** 2 < 20
            else:
                on = ((x + y) % 8 < 3) or ((x - y) % 8 < 3)
            row.extend((255, 255, 255, 255 if on else 0))
        rows.append(bytes(row))

    def chunk(kind, data):
        body = kind + data
        return struct.pack('>I', len(data)) + body + struct.pack('>I', zlib.crc32(body) & 0xffffffff)
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>2I5B', size, size, 8, 6, 0, 0, 0)) +
            chunk(b'IDAT', zlib.compress(b''.join(rows), 9)) + chunk(b'IEND', b''))


def build():
    root = ET.fromstring(load_bench().build())
    fixture = root.find('FixtureType')
    fixture.attrib.update(Name='Spectrum', LongName='BeamCraft Spectrum', ShortName='SPC',
                          Manufacturer='BeamCraft', FixtureTypeID='812ca2a2-e951-46e6-9a17-89ebd65a1301')
    fixture.find('Revisions/Revision').set('Text', 'Synthetic Spectrum profile')
    modes = fixture.find('DMXModes')
    modes.remove(modes[1])
    channels = modes[0].find('DMXChannels')
    groups = fixture.find('AttributeDefinitions/FeatureGroups')
    attrs = fixture.find('AttributeDefinitions/Attributes')
    wheels = ET.Element('Wheels')
    fixture.insert(1, wheels)

    def channel(name, default=0, low=0, high=1, unit='None', group='Color'):
        feature = groups.find(f"FeatureGroup[@Name='{group}']")
        if feature is None:
            feature = ET.SubElement(groups, 'FeatureGroup', Name=group, Pretty=group)
            ET.SubElement(feature, 'Feature', Name=group)
        ET.SubElement(attrs, 'Attribute', Name=name, Pretty=name, Feature=group+'.'+feature[0].get('Name'),
                      PhysicalUnit=unit)
        ch = ET.SubElement(channels, 'DMXChannel', DMXBreak='1', Offset=str(len(channels)+3),
                           Geometry='Beam', InitialFunction=f'Beam_{name}.{name}.{name}')
        logical = ET.SubElement(ch, 'LogicalChannel', Attribute=name)
        return ET.SubElement(logical, 'ChannelFunction', Name=name, Attribute=name, DMXFrom='0/1',
                             Default=f'{default}/1', PhysicalFrom=str(low), PhysicalTo=str(high))

    for component, default in zip('RGBW', [255, 120, 28, 0]):
        channel('ColorAdd_'+component, default, unit='ColorComponent')
    for component in 'CMY':
        channel('ColorSub_'+component, unit='ColorComponent')
    channel('Zoom', 100, 10, 42, 'Angle', 'Beam')
    channel('Iris', 255, group='Beam')
    channel('Shutter1Strobe', high=20, unit='Frequency', group='Beam')
    for attr, wheel_name, slots in [
        ('Color1', 'ColorWheel', [('Open', {}), ('Red', {'Color': '0.68,0.31,100'}),
                                  ('Blue', {'Color': '0.15,0.06,100'})]),
        ('Gobo1', 'GoboWheel', [('Open', {}), ('Dot', {'MediaFileName': 'dot'}),
                                ('Cross', {'MediaFileName': 'cross'})])
    ]:
        wheel = ET.SubElement(wheels, 'Wheel', Name=wheel_name)
        function = channel(attr, group=attr[:-1])
        function.set('Wheel', wheel_name)
        for i, (name, args) in enumerate(slots):
            ET.SubElement(wheel, 'Slot', Name=name, **args)
            ET.SubElement(function, 'ChannelSet', Name=name, DMXFrom=f'{85*i}/1', WheelSlotIndex=str(i+1))

    # Optics reuses the established Standard channels unchanged and adds a seven-channel block.
    optics = ET.fromstring(ET.tostring(modes[0], encoding='unicode'))
    optics.set('Name', 'Optics')
    optics_channels = optics.find('DMXChannels')

    wheel = ET.SubElement(wheels, 'Wheel', Name='OpticsGobos')
    ET.SubElement(wheel, 'Slot', Name='Open')
    ET.SubElement(wheel, 'Slot', Name='Cross', MediaFileName='cross')
    ET.SubElement(wheel, 'Slot', Name='Petals', MediaFileName='petals')
    gobo = optics_channels.find(".//ChannelFunction[@Attribute='Gobo1']")
    gobo.set('Wheel', 'OpticsGobos')
    for slot, name in zip(gobo, ['Open', 'Cross', 'Petals']):
        slot.set('Name', name)

    def add_optics(name, offset, unit='None', group='Beam'):
        feature = groups.find(f"FeatureGroup[@Name='{group}']")
        if feature is None:
            feature = ET.SubElement(groups, 'FeatureGroup', Name=group, Pretty=group)
            ET.SubElement(feature, 'Feature', Name=group)
        ET.SubElement(attrs, 'Attribute', Name=name, Pretty=name,
                      Feature=group+'.'+feature[0].get('Name'), PhysicalUnit=unit)
        ch = ET.SubElement(optics_channels, 'DMXChannel', DMXBreak='1', Offset=str(offset),
                           Geometry='Beam', InitialFunction=f'Beam_{name}.{name}.{name}')
        logical = ET.SubElement(ch, 'LogicalChannel', Attribute=name)
        return logical

    def add_linear(name, offset, low, high, unit='None', default=0):
        logical = add_optics(name, offset, unit)
        ET.SubElement(logical, 'ChannelFunction', Name=name, Attribute=name, DMXFrom='0/1',
                      Default=f'{default}/1', PhysicalFrom=str(low), PhysicalTo=str(high))
        return logical

    ET.SubElement(attrs, 'Attribute', Name='Gobo1WheelSpin', Pretty='Wheel spin',
                  Feature='Gobo.Gobo', PhysicalUnit='AngularSpeed')
    logical = optics_channels.find(".//LogicalChannel[@Attribute='Gobo1']")
    ET.SubElement(logical, 'ChannelFunction', Name='Wheel spin', Attribute='Gobo1WheelSpin',
                  Wheel='OpticsGobos', DMXFrom='240/1', Default='240/1',
                  PhysicalFrom='24', PhysicalTo='120')
    add_linear('Gobo1Pos', 19, 0, 360, 'Angle')
    for name, offset in [('Gobo1PosRotate', 20), ('Prism1PosRotate', 22)]:
        logical = add_optics(name, offset, 'AngularSpeed')
        ET.SubElement(logical, 'ChannelFunction', Name=name, Attribute=name, DMXFrom='0/1',
                      Default='128/1', PhysicalFrom='-180', PhysicalTo='0')
        ET.SubElement(logical, 'ChannelFunction', Name=name+'Positive', Attribute=name, DMXFrom='128/1',
                      Default='128/1', PhysicalFrom='0', PhysicalTo='180')
    logical = add_optics('Prism1', 21)
    fn = ET.SubElement(logical, 'ChannelFunction', Name='Prism1', Attribute='Prism1', DMXFrom='0/1',
                       Default='0/1', PhysicalFrom='0', PhysicalTo='1', Wheel='PrismWheel')
    ET.SubElement(fn, 'ChannelSet', Name='Open', DMXFrom='0/1', WheelSlotIndex='1')
    for slot, (facets, dmx) in enumerate([(3, 64), (6, 128)], 2):
        ET.SubElement(fn, 'ChannelSet', Name=f'{facets} Facets', DMXFrom=f'{dmx}/1',
                      WheelSlotIndex=str(slot))
    wheel = ET.SubElement(wheels, 'Wheel', Name='PrismWheel')
    ET.SubElement(wheel, 'Slot', Name='Open')
    for facets in (3, 6):
        prism = ET.SubElement(wheel, 'Slot', Name=f'{facets} Facets')
        for i in range(facets):
            angle = 2 * math.pi * i / facets
            c, s = math.cos(angle), math.sin(angle)
            # Facets are GDTF matrices; preserve actual computed float precision.
            ET.SubElement(prism, 'Facet', Rotation=(f'{{{c},{s},0}}{{{-s},{c},0}}'
                          f'{{{1.55*c},{1.55*s},1}}'))
    add_linear('Frost1', 23, 0, 1)
    add_linear('CTC', 24, 2500, 10500, 'ColorTemperature', 128)
    add_linear('Focus1', 25, 0, 1, default=128)
    modes.append(optics)
    return ET.tostring(root, encoding='unicode')


def main():
    path = os.path.join(HERE, 'BeamCraft@Spectrum.gdtf')
    with zipfile.ZipFile(path, 'w') as archive:
        for name, data in [('description.xml', build().encode()), ('wheels/dot.png', png('dot')), ('wheels/cross.png', png('cross')), ('wheels/petals.png', png('petals'))]:
            info = zipfile.ZipInfo(name, STAMP)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = 0o644 << 16
            archive.writestr(info, data)

if __name__ == '__main__':
    main()
