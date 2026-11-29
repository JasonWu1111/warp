use warpui::elements::Empty;
use warpui::{App, AppContext, Element, Entity, TypedActionView, View, ViewContext};

use super::super::settings_page::{Category, FilteredPageType, PageType, SettingsWidget};
use super::{
    AppearancePageAction, AppearanceSettingsPageView, CustomBackgroundImageWidget,
    ThemeSelectWidget,
};

struct DummyTestView;

impl Entity for DummyTestView {
    type Event = ();
}

impl View for DummyTestView {
    fn ui_name() -> &'static str {
        "DummyTestView"
    }

    fn render(&self, _: &AppContext) -> Box<dyn Element> {
        Empty::new().finish()
    }
}

impl TypedActionView for DummyTestView {
    type Action = AppearancePageAction;

    fn handle_action(&mut self, _: &Self::Action, _: &mut ViewContext<Self>) {}
}

#[test]
fn custom_background_image_widget_matches_expected_search_queries() {
    App::test((), |mut app| async move {
        app.update(|ctx| {
            let _ = ctx.add_window(Default::default(), |ctx| {
                let widget = CustomBackgroundImageWidget::new(ctx);
                let mut page = PageType::new_categorized(
                    vec![Category::new(
                        "Themes",
                        vec![
                            Box::new(ThemeSelectWidget::default())
                                as Box<dyn SettingsWidget<View = AppearanceSettingsPageView>>,
                            Box::new(widget),
                        ],
                    )],
                    None,
                );

                assert!(page.update_filter("wallpaper", ctx).is_truthy());
                let FilteredPageType::Categorized { categories, .. } = page.get_filtered() else {
                    panic!("expected Categorized page");
                };
                assert_eq!(categories.len(), 1);
                assert_eq!(
                    categories[0].widgets.len(),
                    1,
                    "only CustomBackgroundImageWidget should match 'wallpaper'"
                );

                assert!(
                    page.update_filter("background image opacity", ctx)
                        .is_truthy()
                );
                let FilteredPageType::Categorized { categories, .. } = page.get_filtered() else {
                    panic!("expected Categorized page");
                };
                assert_eq!(categories.len(), 1);
                assert_eq!(categories[0].widgets.len(), 1);

                assert!(!page.update_filter("unrelated xyzzy query", ctx).is_truthy());

                DummyTestView
            });
        });
    });
}
