// CATIA feature tree of a part (T6.3): the objects of the part's feature container (class "CATPrtCont") as records.
//
// A container is an OSMX stream (formats/catia/osm.hpp); the semantic decode of the stream (encode/catpart/osmx.hpp, proven
// byte-exact on the corpus) gives each object a class, a name, typed attributes, a knowledgeware parameter (kind 2 objects) and
// a relation. A feature record per object, in object order:
//   type     the class name; "unknown <n>" for an object the reader cannot decode (n = its object kind byte: 3 and 8 have no
//            header, so no id, class or name)
//   name     the object's name
//   params   attributes that carry a value (name, type name, value as text), the kind 2 parameter ("value" with its unit),
//            and the object's extension entries (type "extension <code>")
//   children the object's `_FtrList` relation (the contained features, in order); parent is the inverse (the first list
//            that holds the object)
//   links    every other relation value: target features by index; targets that are no object of the container as text
// A container the semantic decode refuses (object kinds 3/8, releases before 0xa0, forms not tabulated) is read as an outline:
// one record per object frame with its class, name and id where the header is understood, "unknown <n>" otherwise; no
// params, links or tree (PartFeatures::complete = false).
// Other containers of the part (CATProdCont, CATTmpFeatCont, SPEC/OSMN/OSMB containers of releases before R18) are not read.
#pragma once

#include <optional>

#include "cadcore/bytes.hpp"
#include "cadcore/scene.hpp"

namespace cadcore::formats::catia {

// The part container's feature records; nullopt when the file has no OSMX CATPrtCont (or it is not readable at all).
std::optional<PartFeatures> read_part_features(ByteView file);

// The records of one OSMX stream (what read_part_features does after finding the stream). Throws DecodeError only when
// not even the outline can be read.
PartFeatures features_of_stream(ByteView stream);

// The bytes of the store stream of the first container of class `cls` (Data section class); nullopt when there is none.
std::optional<std::vector<std::uint8_t>> container_stream(ByteView file, std::string_view cls);

}  // namespace cadcore::formats::catia
