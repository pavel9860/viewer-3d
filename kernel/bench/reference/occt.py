"""OCCT (OCP) reference runner.  Parallel switch: BOPAlgo SetRunParallel, BRepMesh isParallel, OSD_ThreadPool size."""
from harness import main, Unsupported

from OCP.gp import gp_Pnt, gp_Ax2, gp_Dir
from OCP.BRepPrimAPI import BRepPrimAPI_MakeBox, BRepPrimAPI_MakeCylinder, BRepPrimAPI_MakeSphere, \
    BRepPrimAPI_MakeCone, BRepPrimAPI_MakeTorus
from OCP.BRepAlgoAPI import BRepAlgoAPI_Cut, BRepAlgoAPI_Fuse, BRepAlgoAPI_Common
from OCP.BRepFilletAPI import BRepFilletAPI_MakeFillet, BRepFilletAPI_MakeChamfer
from OCP.OCP.collections import List_TopoDS_Shape as TopTools_ListOfShape, IndexedMap_TopoDS_Shape_TopTools_ShapeMapHasher as TopTools_IndexedMapOfShape
from OCP.TopExp import TopExp
from OCP.TopAbs import TopAbs_EDGE, TopAbs_FACE, TopAbs_REVERSED
from OCP.TopoDS import TopoDS
from OCP.TopLoc import TopLoc_Location
from OCP.BRep import BRep_Tool
from OCP.BRepTools import BRepTools
from OCP.BRepAdaptor import BRepAdaptor_Curve
from OCP.GeomAbs import GeomAbs_Circle
from OCP.BRepCheck import BRepCheck_Analyzer
from OCP.GProp import GProp_GProps
from OCP.BRepGProp import BRepGProp
from OCP.BRepMesh import BRepMesh_IncrementalMesh
from OCP.STEPControl import STEPControl_Reader
from OCP.IFSelect import IFSelect_RetDone
from OCP.OSD import OSD_ThreadPool
import numpy as np

AXES = {"x": gp_Dir(1, 0, 0), "y": gp_Dir(0, 1, 0), "z": gp_Dir(0, 0, 1)}
BOOL = {"cut": BRepAlgoAPI_Cut, "fuse": BRepAlgoAPI_Fuse, "common": BRepAlgoAPI_Common}


def sub_shapes(shape, kind):
    m = TopTools_IndexedMapOfShape()
    TopExp.MapShapes_s(shape, kind, m)
    return [m.FindKey(i + 1) for i in range(m.Extent())]


class Occt:
    PARALLEL_KINDS = {"bool", "plate", "tess", "tess_sphere"}

    def set_threads(self, n):
        self.parallel = n > 1
        OSD_ThreadPool.DefaultPool_s(n)

    def make(self, s):
        t = s[0]
        if t == "box":
            return BRepPrimAPI_MakeBox(gp_Pnt(*s[1]), gp_Pnt(*s[2])).Shape()
        if t == "cyl":
            _, r, h, axis, at = s
            base = gp_Pnt(*[at[i] - (h / 2 if "xyz"[i] == axis else 0) for i in range(3)])
            return BRepPrimAPI_MakeCylinder(gp_Ax2(base, AXES[axis]), r, h).Shape()
        if t == "sphere":
            return BRepPrimAPI_MakeSphere(s[1]).Shape()
        if t == "cone":
            return BRepPrimAPI_MakeCone(s[1], s[2], s[3]).Shape()
        if t == "torus":
            return BRepPrimAPI_MakeTorus(s[1], s[2]).Shape()
        raise Unsupported(t)

    def _run(self, op, args, tools):
        la, lt = TopTools_ListOfShape(), TopTools_ListOfShape()
        for a in args:
            la.Append(a)
        for t in tools:
            lt.Append(t)
        op.SetArguments(la)
        op.SetTools(lt)
        op.SetRunParallel(self.parallel)
        op.Build()
        if not op.IsDone():
            raise RuntimeError("boolean failed")
        return op.Shape()

    def boolean(self, op, a, b):
        return self._run(BOOL[op](), [a], [b])

    def cut_many(self, a, tools):
        return self._run(BRepAlgoAPI_Cut(), [a], tools)

    def blend(self, kind, shape, d, select):
        mk = BRepFilletAPI_MakeFillet(shape) if kind == "fillet" else BRepFilletAPI_MakeChamfer(shape)
        n = 0
        for e in sub_shapes(shape, TopAbs_EDGE):
            if select == "top_holes":
                c = BRepAdaptor_Curve(TopoDS.Edge(e))
                if c.GetType() != GeomAbs_Circle or c.Circle().Location().Z() < 0:
                    continue
            mk.Add(d, TopoDS.Edge(e))
            n += 1
        if select == "top_holes" and n != 64:
            raise RuntimeError(f"selected {n} edges, expected 64")
        mk.Build()
        if not mk.IsDone():
            raise RuntimeError("blend failed")
        return mk.Shape()

    def measure(self, shape):
        g = GProp_GProps()
        BRepGProp.VolumeProperties_s(shape, g)
        v = g.Mass()
        BRepGProp.SurfaceProperties_s(shape, g)
        return dict(volume=v, area=g.Mass(), faces=len(sub_shapes(shape, TopAbs_FACE)),
                    valid=BRepCheck_Analyzer(shape).IsValid())

    def import_step(self, path):
        r = STEPControl_Reader()
        if r.ReadFile(path) != IFSelect_RetDone:
            raise RuntimeError("STEP read failed")
        r.TransferRoots()
        return r.OneShape()

    def tessellate(self, shape, chord, ang):
        BRepMesh_IncrementalMesh(shape, chord, False, ang, self.parallel)
        return shape

    def clean_mesh(self, shape):
        BRepTools.Clean_s(shape)

    def mesh(self, shape):
        pts, tris, off = [], [], 0
        for f in sub_shapes(shape, TopAbs_FACE):
            loc = TopLoc_Location()
            t = BRep_Tool.Triangulation_s(TopoDS.Face(f), loc)
            if t is None:
                continue
            tr = loc.Transformation()
            for i in range(1, t.NbNodes() + 1):
                p = t.Node(i).Transformed(tr)
                pts.append((p.X(), p.Y(), p.Z()))
            rev = f.Orientation() == TopAbs_REVERSED
            for i in range(1, t.NbTriangles() + 1):
                a, b, c = t.Triangle(i).Get()
                tris.append((off + a - 1, off + (c if rev else b) - 1, off + (b if rev else c) - 1))
            off += t.NbNodes()
        return np.array(pts), np.array(tris)

    def force(self, r):
        pass


if __name__ == "__main__":
    main(Occt, "occt")
