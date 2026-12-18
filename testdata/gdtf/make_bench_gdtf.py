#!/usr/bin/env python3
"""Generate a deterministic, synthetic two-mode moving-head GDTF fixture."""
import os
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
STAMP = (2026, 12, 18, 0, 0, 0)


def matrix(z=0, x=0, y=0, sideways=False):
    if sideways:
        return "{0,0,1,%g}{0,1,0,%g}{-1,0,0,%g}{0,0,0,1}" % (x, y, z)
    return "{1,0,0,%g}{0,1,0,%g}{0,0,1,%g}{0,0,0,1}" % (x, y, z)


def assembly():
    """A portable, articulated spot made entirely from GDTF primitives (dimensions in mm)."""
    models = {}

    def shape(name, kind, length, width, height):
        models[name] = (f'<Model Name="{name}" Length="{length/1000:g}" Width="{width/1000:g}" '
                        f'Height="{height/1000:g}" PrimitiveType="{kind}"/>')
        return name

    def part(name, model, z, x=0, y=0, sideways=False):
        pos = matrix(z/1000, x/1000, y/1000, sideways)
        return f'<Geometry Name="{name}" Model="{model}" Position="{pos}"/>'

    base = shape("BaseModel", "Base1_1", 386, 252, 92)
    yoke = shape("YokeModel", "Yoke", 360, 116, 278)
    head = shape("HeadModel", "Head", 237, 241, 208)
    lens = shape("LensModel", "Cylinder", 140, 140, 2)
    housing = [
        part("Top", shape("Lid", "Cube", 402, 266, 10), -5),
        part("Bottom", "Lid", -88),
        part("Bearing", shape("Turntable", "Cylinder", 232, 232, 23), -104),
        part("Display", shape("Panel", "Cube", 112, 6, 48), -46, y=-128),
    ]
    joints = []
    for side, sign in [("Left", -1), ("Right", 1)]:
        joints.append(part(side+"Pivot", shape("Pivot", "Cylinder", 116, 116, 61),
                           -97, sign*156, sideways=True))
        joints.append(part(side+"Hub", shape("Hub", "Cylinder", 82, 82, 7),
                           -97, sign*189, sideways=True))
        for i in range(6):
            housing.append(part(f"{side}Vent{i}", shape("Fin", "Cube", 68, 6, 3),
                                -26-8*i, sign*128, -128))

    barrel = []
    for name, diameter, height, z in [
        ("RearCover", 215, 25, 115), ("Fan", 165, 12, 133),
        ("Shoulder", 247, 12, -96), ("Barrel", 207, 42, -119),
        ("Rim", 217, 8, -139), ("Collar", 183, 22, -153),
        ("Bezel", 166, 6, -166),
    ]:
        barrel.append(part(name, shape(name+"Model", "Cylinder", diameter, diameter, height), z))
    for i in range(7):
        barrel.append(part(f"Rib{i}", shape("Rib", "Cylinder", 251, 251, 5), 38+i*10))

    tree = (f'<Geometry Name="Base" Model="{base}" Position="{matrix()}">{"".join(housing)}'
            f'<Axis Name="Yoke" Model="{yoke}" Position="{matrix(-0.255)}">{"".join(joints)}'
            f'<Axis Name="Head" Model="{head}" Position="{matrix(-0.097)}">{"".join(barrel)}'
            f'<Beam Name="Beam" Model="{lens}" Position="{matrix(-0.17)}" LampType="LED" '
            'BeamRadius="0.07" PowerConsumption="300" LuminousFlux="12000" BeamAngle="16" '
            'FieldAngle="22" BeamType="Spot"/></Axis></Axis></Geometry>')
    return f'<Models>{"".join(models.values())}</Models><Geometries>{tree}</Geometries>'


def channel(offset, geometry, attribute, ranges, initial):
    width = 1 + offset.count(',')
    functions = ''.join(
        f'<ChannelFunction Name="{name}" Attribute="{attribute}" DMXFrom="{first}/{width}" '
        f'PhysicalFrom="{low}" PhysicalTo="{high}" Default="{default}/{width}"/>'
        for name, first, low, high, default in ranges)
    return (f'<DMXChannel DMXBreak="1" Offset="{offset}" Geometry="{geometry}" '
            f'InitialFunction="{geometry}_{attribute}.{attribute}.{initial}">'
            f'<LogicalChannel Attribute="{attribute}">{functions}</LogicalChannel></DMXChannel>')


def mode(name, fine):
    home = 32768 if fine else 128
    channels = [
        channel("1,2" if fine else "1", "Yoke", "Pan", [("Pan", 0, -270, 270, home)], "Pan"),
        channel("3,4" if fine else "2", "Head", "Tilt", [("Tilt", 0, -135, 135, home)], "Tilt"),
        channel("5" if fine else "3", "Beam", "Dimmer", [("Dimmer", 0, 0, 1, 255)], "Dimmer"),
        channel("6" if fine else "4", "Beam", "Shutter1",
                [("Closed", 0, 0, 0, 0), ("Open", 8, 1, 1, 255)], "Open")]
    return f'<DMXMode Name="{name}" Geometry="Base"><DMXChannels>{"".join(channels)}</DMXChannels></DMXMode>'


def build():
    groups = [("Position", "PanTilt"), ("Dimmer", "Dimmer"), ("Beam", "Shutter")]
    features = ''.join(f'<FeatureGroup Name="{g}" Pretty="{g}"><Feature Name="{f}"/></FeatureGroup>'
                       for g, f in groups)
    attrs = ''.join(f'<Attribute Name="{n}" Pretty="{n}" Feature="{f}" PhysicalUnit="{unit}"/>'
                    for n, f, unit in [("Pan", "Position.PanTilt", "Angle"),
                                       ("Tilt", "Position.PanTilt", "Angle"),
                                       ("Dimmer", "Dimmer.Dimmer", "None"),
                                       ("Shutter1", "Beam.Shutter", "None")])
    defs = (f'<AttributeDefinitions><FeatureGroups>{features}</FeatureGroups>'
            f'<Attributes>{attrs}</Attributes></AttributeDefinitions>')
    modes = [mode("Standard", True), mode("Basic", False)]
    return f'''<?xml version="1.0" encoding="UTF-8"?>
<GDTF DataVersion="1.2"><FixtureType Name="Bench Spot" ShortName="BSP" LongName="FixtureCraft Bench Spot" Manufacturer="FixtureCraft" Description="Synthetic moving head spot for fixture bench tests." FixtureTypeID="d02a8b87-1f24-4ca7-9e45-39c86d1e4ba1" CanHaveChildren="No">
{defs}
<PhysicalDescriptions><Properties><Weight Value="21"/><PowerConsumption Value="480" PowerFactor="0.95" Connector="Power In" VoltageLow="100" VoltageHigh="240"/></Properties></PhysicalDescriptions>
{assembly()}
<DMXModes>{''.join(modes)}</DMXModes><Revisions><Revision Text="synthetic bench fixture" Date="2026-12-18T00:00:00" UserID="0"/></Revisions></FixtureType></GDTF>'''


def main():
    path = os.path.join(HERE, 'FixtureCraft@Bench Spot.gdtf')
    with zipfile.ZipFile(path, 'w') as archive:
        info = zipfile.ZipInfo('description.xml', STAMP)
        info.compress_type = zipfile.ZIP_DEFLATED
        info.external_attr = 0o644 << 16
        archive.writestr(info, build())


if __name__ == '__main__':
    main()
