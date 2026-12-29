//! What a scene is as a whole: how far it reaches.

use super::*;

impl Measurer {
    /// The box around all of its land and everything solid in it.
    pub fn reaches(&self) -> Option<Span> {
        let world = &self.view.scene.world;
        let lands = self.lands.iter().filter_map(|(_, land)| {
            let ((low, high), (least, most)) = (land.reaches(), land.range(world)?);
            Some((low + Vec3::Y * least, high + Vec3::Y * most))
        });
        join(lands.chain(self.solids.iter().map(|solid| solid.span)))
    }
}
