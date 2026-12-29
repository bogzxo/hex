use bevy::prelude::*;

const SPEED: f32 = 300.0;

#[derive(Component)]
struct Player;

fn main() {
    let window = Window { title: {{json}}.into(), ..default() };
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin { primary_window: Some(window), ..default() }))
        .add_systems(Startup, setup)
        .add_systems(Update, move_player)
        .run();
}

fn setup(mut commands: Commands) {
    commands.spawn(Camera2d);
    commands.spawn((Player, Sprite::from_color(Color::srgb(0.3, 0.6, 1.0), Vec2::splat(64.0))));
}

fn move_player(keys: Res<ButtonInput<KeyCode>>, time: Res<Time>, mut player: Single<&mut Transform, With<Player>>) {
    let axis = |less, more| f32::from(keys.pressed(more)) - f32::from(keys.pressed(less));
    let direction = Vec2::new(axis(KeyCode::ArrowLeft, KeyCode::ArrowRight), axis(KeyCode::ArrowDown, KeyCode::ArrowUp));
    player.translation += step(direction, time.delta_secs()).extend(0.0);
}

/// How far the player moves in a frame, the same in every direction.
fn step(direction: Vec2, seconds: f32) -> Vec2 {
    direction.normalize_or_zero() * SPEED * seconds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagonal_steps_are_not_longer() {
        assert!((step(Vec2::ONE, 1.0).length() - SPEED).abs() < 0.01);
        assert_eq!(step(Vec2::ZERO, 1.0), Vec2::ZERO);
    }
}
