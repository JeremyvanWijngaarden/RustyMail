//! A menu that floats below its anchor, over whatever comes after it, like a combo box's list.
//! Built like iced's tooltip: the anchor lays out as usual, the menu lives in an overlay.

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{self, Widget};
use iced::advanced::{Clipboard, Shell, overlay, renderer};
use iced::{Element, Event, Length, Point, Rectangle, Size, Vector, mouse};

pub struct Dropdown<'a, Message> {
    anchor: Element<'a, Message>,
    menu: Option<Element<'a, Message>>,
    dismiss: Option<Message>,
}

/// `menu`, when there is one, floats right below `anchor`.
pub fn dropdown<'a, Message>(
    anchor: impl Into<Element<'a, Message>>,
    menu: Option<Element<'a, Message>>,
) -> Dropdown<'a, Message> {
    Dropdown {
        anchor: anchor.into(),
        menu,
        dismiss: None,
    }
}

impl<Message> Dropdown<'_, Message> {
    /// Sent by a click beside the open menu.
    pub fn on_dismiss(mut self, message: Message) -> Self {
        self.dismiss = Some(message);
        self
    }
}

impl<'a, Message: Clone> Widget<Message, iced::Theme, iced::Renderer> for Dropdown<'a, Message> {
    fn children(&self) -> Vec<widget::Tree> {
        let mut trees = vec![widget::Tree::new(&self.anchor)];
        trees.extend(self.menu.as_ref().map(widget::Tree::new));
        trees
    }

    fn diff(&self, tree: &mut widget::Tree) {
        match &self.menu {
            Some(menu) => tree.diff_children(&[self.anchor.as_widget(), menu.as_widget()]),
            None => tree.diff_children(&[self.anchor.as_widget()]),
        }
    }

    fn size(&self) -> Size<Length> {
        self.anchor.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.anchor.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut widget::Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.anchor
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn update(
        &mut self,
        tree: &mut widget::Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.anchor.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &widget::Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.anchor.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &widget::Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.anchor.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn operate(
        &mut self,
        tree: &mut widget::Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        // Focus and text input operations reach the anchor's text field.
        self.anchor
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut widget::Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
        let mut trees = tree.children.iter_mut();
        let anchor = self.anchor.as_widget_mut().overlay(
            trees.next()?,
            layout,
            renderer,
            viewport,
            translation,
        );
        let bounds = layout.bounds();
        let menu = match (&mut self.menu, trees.next()) {
            (Some(menu), Some(tree)) => Some(overlay::Element::new(Box::new(Menu {
                menu,
                tree,
                position: Point::new(bounds.x, bounds.y + bounds.height) + translation,
                width: bounds.width,
                dismiss: self.dismiss.clone(),
            }))),
            _ => None,
        };
        let all: Vec<_> = anchor.into_iter().chain(menu).collect();
        (!all.is_empty()).then(|| overlay::Group::with_children(all).overlay())
    }
}

struct Menu<'a, 'b, Message> {
    menu: &'b mut Element<'a, Message>,
    tree: &'b mut widget::Tree,
    position: Point,
    width: f32,
    dismiss: Option<Message>,
}

impl<Message: Clone> overlay::Overlay<Message, iced::Theme, iced::Renderer>
    for Menu<'_, '_, Message>
{
    fn layout(&mut self, renderer: &iced::Renderer, bounds: Size) -> layout::Node {
        // As wide as the anchor at most, and never past the window's bottom.
        let room = Size::new(self.width, (bounds.height - self.position.y).max(0.0));
        let limits = layout::Limits::new(Size::ZERO, room);
        self.menu
            .as_widget_mut()
            .layout(self.tree, renderer, &limits)
            .move_to(self.position)
    }

    fn draw(
        &self,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        self.menu.as_widget().draw(
            self.tree,
            renderer,
            theme,
            style,
            layout,
            cursor,
            &layout.bounds(),
        );
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        if let Event::Mouse(mouse::Event::ButtonPressed(_)) = event
            && !cursor.is_over(layout.bounds())
            && let Some(dismiss) = &self.dismiss
        {
            shell.publish(dismiss.clone());
        }
        self.menu.as_widget_mut().update(
            self.tree,
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            &layout.bounds(),
        );
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.menu.as_widget().mouse_interaction(
            self.tree,
            layout,
            cursor,
            &layout.bounds(),
            renderer,
        )
    }
}

impl<'a, Message: Clone + 'a> From<Dropdown<'a, Message>> for Element<'a, Message> {
    fn from(dropdown: Dropdown<'a, Message>) -> Self {
        Element::new(dropdown)
    }
}
